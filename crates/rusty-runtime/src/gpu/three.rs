//! Imperative Three.js runtime backed by `glam` math and bridged to Rusty's native `wgpu`
//! [`Scene3D`] scene graph.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{EulerRot, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
use rusty_style::Color;
use serde_json::Value;

use crate::gpu::mesh::{
    Vertex3D, build_box, build_cylinder, build_plane, build_sphere, build_torus,
};
use crate::gpu::types::{Camera3D, Geometry3D, Material3D, Scene3D, SceneObject};
use crate::gpu::webgl2::WebGL2RenderingContext;
use crate::js_web::HTMLCanvasElement;
use crate::timers::{math_random, now_ms};

static NEXT_THREE_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> f64 {
    NEXT_THREE_ID.fetch_add(1, Ordering::Relaxed) as f64
}

// ---------------------------------------------------------------------------
// Constants (three_const + top-level re-export)
// ---------------------------------------------------------------------------

/// Three.js-compatible constants namespace.
pub mod three_const {
    pub const FRONT_SIDE: f64 = 0.0;
    pub const BACK_SIDE: f64 = 1.0;
    pub const DOUBLE_SIDE: f64 = 2.0;

    pub const NO_BLENDING: f64 = 0.0;
    pub const NORMAL_BLENDING: f64 = 1.0;
    pub const ADDITIVE_BLENDING: f64 = 2.0;
    pub const SUBTRACTIVE_BLENDING: f64 = 3.0;
    pub const MULTIPLY_BLENDING: f64 = 4.0;

    pub const NEAREST_FILTER: f64 = 1003.0;
    pub const LINEAR_FILTER: f64 = 1006.0;
    pub const LINEAR_MIPMAP_LINEAR_FILTER: f64 = 1008.0;

    pub const REPEAT_WRAPPING: f64 = 1000.0;
    pub const CLAMP_TO_EDGE_WRAPPING: f64 = 1001.0;
    pub const MIRRORED_REPEAT_WRAPPING: f64 = 1002.0;

    pub const RGBA_FORMAT: f64 = 1023.0;
    pub const RGB_FORMAT: f64 = 1022.0;
    pub const RED_FORMAT: f64 = 1028.0;
    pub const RG_FORMAT: f64 = 1030.0;
    pub const DEPTH_FORMAT: f64 = 1026.0;

    pub const UNSIGNED_BYTE_TYPE: f64 = 1009.0;
    pub const UNSIGNED_SHORT_TYPE: f64 = 1012.0;
    pub const UNSIGNED_INT_TYPE: f64 = 1014.0;
    pub const FLOAT_TYPE: f64 = 1015.0;
    pub const HALF_FLOAT_TYPE: f64 = 1016.0;

    pub const NO_COLOR_SPACE: &str = "";
    pub const SRGB_COLOR_SPACE: &str = "srgb";
    pub const LINEAR_SRGB_COLOR_SPACE: &str = "srgb-linear";

    pub const NO_TONE_MAPPING: f64 = 0.0;
    pub const LINEAR_TONE_MAPPING: f64 = 1.0;
    pub const REINHARD_TONE_MAPPING: f64 = 2.0;
    pub const CINEON_TONE_MAPPING: f64 = 3.0;
    pub const ACES_FILMIC_TONE_MAPPING: f64 = 4.0;

    /// Three.js `THREE.MOUSE` enum constants.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ThreeMouseConst {
        pub left: f64,
        pub middle: f64,
        pub right: f64,
        pub rotate: f64,
        pub dolly: f64,
        pub pan: f64,
    }

    pub const MOUSE: ThreeMouseConst = ThreeMouseConst {
        left: 0.0,
        middle: 1.0,
        right: 2.0,
        rotate: 0.0,
        dolly: 1.0,
        pan: 2.0,
    };

    /// Three.js `THREE.TOUCH` enum constants.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ThreeTouchConst {
        pub rotate: f64,
        pub pan: f64,
        pub dolly_pan: f64,
        pub dolly_rotate: f64,
    }

    pub const TOUCH: ThreeTouchConst = ThreeTouchConst {
        rotate: 0.0,
        pan: 1.0,
        dolly_pan: 2.0,
        dolly_rotate: 3.0,
    };
}

pub use three_const::*;

// ---------------------------------------------------------------------------
// Math Types
// ---------------------------------------------------------------------------

/// 2D vector matching `THREE.Vector2`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector2 {
    pub x: f64,
    pub y: f64,
}

impl Vector2 {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn set(&mut self, x: f64, y: f64) -> &mut Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn copy(&mut self, v: &Vector2) -> &mut Self {
        *self = *v;
        self
    }

    pub fn add(&mut self, v: &Vector2) -> &mut Self {
        let r = self.to_glam() + v.to_glam();
        self.set(r.x as f64, r.y as f64)
    }

    pub fn sub(&mut self, v: &Vector2) -> &mut Self {
        let r = self.to_glam() - v.to_glam();
        self.set(r.x as f64, r.y as f64)
    }

    pub fn multiply_scalar(&mut self, s: f64) -> &mut Self {
        let r = self.to_glam() * (s as f32);
        self.set(r.x as f64, r.y as f64)
    }

    pub fn length(&self) -> f64 {
        self.to_glam().length() as f64
    }

    pub fn normalize(&mut self) -> &mut Self {
        let v = self.to_glam().normalize_or_zero();
        self.set(v.x as f64, v.y as f64)
    }

    pub fn dot(&self, v: &Vector2) -> f64 {
        self.to_glam().dot(v.to_glam()) as f64
    }

    pub fn distance_to(&self, v: &Vector2) -> f64 {
        self.to_glam().distance(v.to_glam()) as f64
    }

    pub fn lerp(&mut self, v: &Vector2, alpha: f64) -> &mut Self {
        let r = self.to_glam().lerp(v.to_glam(), alpha as f32);
        self.set(r.x as f64, r.y as f64)
    }

    pub fn to_array(&self) -> [f64; 2] {
        [self.x, self.y]
    }

    pub fn from_array(&mut self, arr: &[f64]) -> &mut Self {
        if arr.len() >= 2 {
            self.x = arr[0];
            self.y = arr[1];
        }
        self
    }

    pub fn to_glam(&self) -> Vec2 {
        Vec2::new(self.x as f32, self.y as f32)
    }
}

/// 3D vector matching `THREE.Vector3`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vector3 {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn set(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        self.x = x;
        self.y = y;
        self.z = z;
        self
    }

    pub fn set_scalar(&mut self, s: f64) -> &mut Self {
        self.set(s, s, s)
    }

    /// Two-component setter emitted by generated code for 2D-style vector
    /// writes (`scale.insert(w, h)`): updates `x`/`y`, leaves `z` untouched.
    pub fn insert(&mut self, x: f64, y: f64) -> &mut Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn copy(&mut self, v: &Vector3) -> &mut Self {
        *self = *v;
        self
    }

    pub fn add(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam() + v.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn add_vectors(&mut self, a: &Vector3, b: &Vector3) -> &mut Self {
        let r = a.to_glam() + b.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn add_scaled_vector(&mut self, v: &Vector3, s: f64) -> &mut Self {
        let r = self.to_glam() + v.to_glam() * (s as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn sub(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam() - v.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn sub_vectors(&mut self, a: &Vector3, b: &Vector3) -> &mut Self {
        let r = a.to_glam() - b.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn multiply(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam() * v.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn multiply_scalar(&mut self, s: f64) -> &mut Self {
        let r = self.to_glam() * (s as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn divide_scalar(&mut self, s: f64) -> &mut Self {
        if s == 0.0 {
            self.set(0.0, 0.0, 0.0)
        } else {
            self.multiply_scalar(1.0 / s)
        }
    }

    pub fn length(&self) -> f64 {
        self.to_glam().length() as f64
    }

    pub fn length_sq(&self) -> f64 {
        self.to_glam().length_squared() as f64
    }

    pub fn normalize(&mut self) -> &mut Self {
        let v = self.to_glam().normalize_or_zero();
        self.set(v.x as f64, v.y as f64, v.z as f64)
    }

    pub fn dot(&self, v: &Vector3) -> f64 {
        self.to_glam().dot(v.to_glam()) as f64
    }

    pub fn cross(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam().cross(v.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn cross_vectors(&mut self, a: &Vector3, b: &Vector3) -> &mut Self {
        let r = a.to_glam().cross(b.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn distance_to(&self, v: &Vector3) -> f64 {
        self.to_glam().distance(v.to_glam()) as f64
    }

    pub fn distance_to_squared(&self, v: &Vector3) -> f64 {
        self.to_glam().distance_squared(v.to_glam()) as f64
    }

    pub fn lerp(&mut self, v: &Vector3, alpha: f64) -> &mut Self {
        let r = self.to_glam().lerp(v.to_glam(), alpha as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn lerp_vectors(&mut self, a: &Vector3, b: &Vector3, alpha: f64) -> &mut Self {
        let r = a.to_glam().lerp(b.to_glam(), alpha as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn negate(&mut self) -> &mut Self {
        self.set(-self.x, -self.y, -self.z)
    }

    pub fn min(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam().min(v.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn max(&mut self, v: &Vector3) -> &mut Self {
        let r = self.to_glam().max(v.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn clamp(&mut self, min: &Vector3, max: &Vector3) -> &mut Self {
        let r = self.to_glam().clamp(min.to_glam(), max.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn apply_matrix4(&mut self, m: &Matrix4) -> &mut Self {
        let r = m.to_glam().project_point3(self.to_glam());
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn apply_quaternion(&mut self, q: &Quaternion) -> &mut Self {
        let r = q.to_glam() * self.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64)
    }

    pub fn apply_euler(&mut self, e: &Euler) -> &mut Self {
        let mut q = Quaternion::identity();
        q.set_from_euler(e);
        self.apply_quaternion(&q)
    }

    pub fn set_from_matrix_position(&mut self, m: &Matrix4) -> &mut Self {
        self.set(m.elements[12], m.elements[13], m.elements[14])
    }

    pub fn to_array(&self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    pub fn from_array(&mut self, arr: &[f64]) -> &mut Self {
        if arr.len() >= 3 {
            self.x = arr[0];
            self.y = arr[1];
            self.z = arr[2];
        }
        self
    }

    pub fn equals(&self, v: &Vector3) -> bool {
        self.x == v.x && self.y == v.y && self.z == v.z
    }

    pub fn to_glam(&self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }
}

/// 4D vector matching `THREE.Vector4`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector4 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Vector4 {
    pub fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self { x, y, z, w }
    }

    pub fn set(&mut self, x: f64, y: f64, z: f64, w: f64) -> &mut Self {
        self.x = x;
        self.y = y;
        self.z = z;
        self.w = w;
        self
    }

    pub fn copy(&mut self, v: &Vector4) -> &mut Self {
        *self = *v;
        self
    }

    pub fn lerp(&mut self, v: &Vector4, alpha: f64) -> &mut Self {
        let r = self.to_glam().lerp(v.to_glam(), alpha as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn to_array(&self) -> [f64; 4] {
        [self.x, self.y, self.z, self.w]
    }

    pub fn to_glam(&self) -> Vec4 {
        Vec4::new(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

fn parse_euler_rot(order: &str) -> EulerRot {
    match order {
        "YXZ" => EulerRot::YXZ,
        "ZXY" => EulerRot::ZXY,
        "ZYX" => EulerRot::ZYX,
        "YZX" => EulerRot::YZX,
        "XZY" => EulerRot::XZY,
        _ => EulerRot::XYZ,
    }
}

/// Euler angles matching `THREE.Euler`.
#[derive(Debug, Clone, PartialEq)]
pub struct Euler {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub order: String,
}

impl Default for Euler {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            order: "XYZ".to_string(),
        }
    }
}

impl Euler {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self {
            x,
            y,
            z,
            order: "XYZ".to_string(),
        }
    }

    pub fn with_order(x: f64, y: f64, z: f64, order: impl Into<String>) -> Self {
        Self {
            x,
            y,
            z,
            order: order.into(),
        }
    }

    pub fn set(&mut self, x: f64, y: f64, z: f64, order: impl Into<String>) -> &mut Self {
        self.x = x;
        self.y = y;
        self.z = z;
        self.order = order.into();
        self
    }

    pub fn set_from_quaternion(&mut self, q: &Quaternion) -> &mut Self {
        let rot = parse_euler_rot(&self.order);
        let (a, b, c) = q.to_glam().normalize().to_euler(rot);
        let (x, y, z) = match rot {
            EulerRot::XYZ => (a, b, c),
            EulerRot::YXZ => (b, a, c),
            EulerRot::ZXY => (b, c, a),
            EulerRot::ZYX => (c, b, a),
            EulerRot::YZX => (c, a, b),
            EulerRot::XZY => (a, c, b),
            _ => (a, b, c),
        };
        self.x = x as f64;
        self.y = y as f64;
        self.z = z as f64;
        self
    }

    pub fn copy(&mut self, e: &Euler) -> &mut Self {
        *self = e.clone();
        self
    }
}

/// Unit quaternion matching `THREE.Quaternion`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quaternion {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl Default for Quaternion {
    fn default() -> Self {
        Self::identity()
    }
}

impl Quaternion {
    pub fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self { x, y, z, w }
    }

    pub fn identity() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        }
    }

    pub fn set(&mut self, x: f64, y: f64, z: f64, w: f64) -> &mut Self {
        self.x = x;
        self.y = y;
        self.z = z;
        self.w = w;
        self
    }

    pub fn set_from_euler(&mut self, e: &Euler) -> &mut Self {
        let rot = parse_euler_rot(&e.order);
        let (a, b, c) = match rot {
            EulerRot::XYZ => (e.x, e.y, e.z),
            EulerRot::YXZ => (e.y, e.x, e.z),
            EulerRot::ZXY => (e.z, e.x, e.y),
            EulerRot::ZYX => (e.z, e.y, e.x),
            EulerRot::YZX => (e.y, e.z, e.x),
            EulerRot::XZY => (e.x, e.z, e.y),
            _ => (e.x, e.y, e.z),
        };
        let q = Quat::from_euler(rot, a as f32, b as f32, c as f32);
        self.set(q.x as f64, q.y as f64, q.z as f64, q.w as f64)
    }

    pub fn set_from_axis_angle(&mut self, axis: &Vector3, angle: f64) -> &mut Self {
        let q = Quat::from_axis_angle(axis.to_glam().normalize_or_zero(), angle as f32);
        self.set(q.x as f64, q.y as f64, q.z as f64, q.w as f64)
    }

    pub fn set_from_rotation_matrix(&mut self, m: &Matrix4) -> &mut Self {
        let m3 = Mat3::from_mat4(m.to_glam());
        let q = Quat::from_mat3(&m3).normalize();
        self.set(q.x as f64, q.y as f64, q.z as f64, q.w as f64)
    }

    pub fn set_from_unit_vectors(&mut self, v_from: &Vector3, v_to: &Vector3) -> &mut Self {
        let q = Quat::from_rotation_arc(
            v_from.to_glam().normalize_or_zero(),
            v_to.to_glam().normalize_or_zero(),
        );
        self.set(q.x as f64, q.y as f64, q.z as f64, q.w as f64)
    }

    pub fn multiply(&mut self, q: &Quaternion) -> &mut Self {
        let r = self.to_glam() * q.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn premultiply(&mut self, q: &Quaternion) -> &mut Self {
        let r = q.to_glam() * self.to_glam();
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn slerp(&mut self, q: &Quaternion, t: f64) -> &mut Self {
        let r = self
            .to_glam()
            .normalize()
            .slerp(q.to_glam().normalize(), t as f32);
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn invert(&mut self) -> &mut Self {
        let r = self.to_glam().inverse();
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn normalize(&mut self) -> &mut Self {
        let r = self.to_glam().normalize();
        self.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64)
    }

    pub fn copy(&mut self, q: &Quaternion) -> &mut Self {
        *self = *q;
        self
    }

    pub fn to_glam(&self) -> Quat {
        Quat::from_xyzw(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

/// Column-major 3x3 matrix matching `THREE.Matrix3`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix3 {
    pub elements: [f64; 9],
}

impl Default for Matrix3 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Matrix3 {
    pub fn identity() -> Self {
        Self {
            elements: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set(
        &mut self,
        n11: f64,
        n12: f64,
        n13: f64,
        n21: f64,
        n22: f64,
        n23: f64,
        n31: f64,
        n32: f64,
        n33: f64,
    ) -> &mut Self {
        self.elements = [n11, n21, n31, n12, n22, n32, n13, n23, n33];
        self
    }

    fn to_glam(self) -> Mat3 {
        let mut arr = [0.0f32; 9];
        for (dst, &src) in arr.iter_mut().zip(&self.elements) {
            *dst = src as f32;
        }
        Mat3::from_cols_array(&arr)
    }

    fn set_from_glam(&mut self, m: Mat3) -> &mut Self {
        let arr = m.to_cols_array();
        for (dst, &src) in self.elements.iter_mut().zip(&arr) {
            *dst = src as f64;
        }
        self
    }

    pub fn transpose(&mut self) -> &mut Self {
        self.set_from_glam(self.to_glam().transpose())
    }

    pub fn invert(&mut self) -> &mut Self {
        self.set_from_glam(self.to_glam().inverse())
    }

    pub fn copy(&mut self, m: &Matrix3) -> &mut Self {
        *self = *m;
        self
    }

    pub fn to_array(&self) -> [f64; 9] {
        self.elements
    }
}

/// Column-major 4x4 matrix matching `THREE.Matrix4`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix4 {
    pub elements: [f64; 16],
}

impl Default for Matrix4 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Matrix4 {
    pub fn identity() -> Self {
        Self {
            elements: [
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set(
        &mut self,
        n11: f64,
        n12: f64,
        n13: f64,
        n14: f64,
        n21: f64,
        n22: f64,
        n23: f64,
        n24: f64,
        n31: f64,
        n32: f64,
        n33: f64,
        n34: f64,
        n41: f64,
        n42: f64,
        n43: f64,
        n44: f64,
    ) -> &mut Self {
        self.elements = [
            n11, n21, n31, n41, //
            n12, n22, n32, n42, //
            n13, n23, n33, n43, //
            n14, n24, n34, n44,
        ];
        self
    }

    pub fn multiply(&mut self, m: &Matrix4) -> &mut Self {
        let r = self.to_glam() * m.to_glam();
        *self = Self::from_glam(r);
        self
    }

    pub fn multiply_matrices(&mut self, a: &Matrix4, b: &Matrix4) -> &mut Self {
        let r = a.to_glam() * b.to_glam();
        *self = Self::from_glam(r);
        self
    }

    pub fn premultiply(&mut self, m: &Matrix4) -> &mut Self {
        let r = m.to_glam() * self.to_glam();
        *self = Self::from_glam(r);
        self
    }

    pub fn invert(&mut self) -> &mut Self {
        let r = self.to_glam().inverse();
        *self = Self::from_glam(r);
        self
    }

    pub fn transpose(&mut self) -> &mut Self {
        let r = self.to_glam().transpose();
        *self = Self::from_glam(r);
        self
    }

    pub fn make_translation(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        *self = Self::from_glam(Mat4::from_translation(Vec3::new(
            x as f32, y as f32, z as f32,
        )));
        self
    }

    pub fn make_rotation_x(&mut self, theta: f64) -> &mut Self {
        *self = Self::from_glam(Mat4::from_rotation_x(theta as f32));
        self
    }

    pub fn make_rotation_y(&mut self, theta: f64) -> &mut Self {
        *self = Self::from_glam(Mat4::from_rotation_y(theta as f32));
        self
    }

    pub fn make_rotation_z(&mut self, theta: f64) -> &mut Self {
        *self = Self::from_glam(Mat4::from_rotation_z(theta as f32));
        self
    }

    pub fn make_scale(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        *self = Self::from_glam(Mat4::from_scale(Vec3::new(x as f32, y as f32, z as f32)));
        self
    }

    pub fn make_perspective(
        &mut self,
        left: f64,
        right: f64,
        top: f64,
        bottom: f64,
        near: f64,
        far: f64,
    ) -> &mut Self {
        let x = 2.0 * near / (right - left);
        let y = 2.0 * near / (top - bottom);
        let a = (right + left) / (right - left);
        let b = (top + bottom) / (top - bottom);
        let c = -(far + near) / (far - near);
        let d = -2.0 * far * near / (far - near);
        self.elements = [
            x, 0.0, 0.0, 0.0, //
            0.0, y, 0.0, 0.0, //
            a, b, c, -1.0, //
            0.0, 0.0, d, 0.0,
        ];
        self
    }

    pub fn make_orthographic(
        &mut self,
        left: f64,
        right: f64,
        top: f64,
        bottom: f64,
        near: f64,
        far: f64,
    ) -> &mut Self {
        let w = 1.0 / (right - left);
        let h = 1.0 / (top - bottom);
        let p = 1.0 / (far - near);
        let x = (right + left) * w;
        let y = (top + bottom) * h;
        let z = (far + near) * p;
        self.elements = [
            2.0 * w,
            0.0,
            0.0,
            0.0, //
            0.0,
            2.0 * h,
            0.0,
            0.0, //
            0.0,
            0.0,
            -2.0 * p,
            0.0, //
            -x,
            -y,
            -z,
            1.0,
        ];
        self
    }

    pub fn look_at(&mut self, eye: &Vector3, target: &Vector3, up: &Vector3) -> &mut Self {
        let mut z = eye.to_glam() - target.to_glam();
        if z.length_squared() < 1e-12 {
            z = Vec3::Z;
        } else {
            z = z.normalize();
        }
        let mut x = up.to_glam().cross(z);
        if x.length_squared() < 1e-12 {
            if up.z.abs() == 1.0 {
                z.x += 0.0001;
            } else {
                z.z += 0.0001;
            }
            z = z.normalize();
            x = up.to_glam().cross(z);
        }
        x = x.normalize();
        let y = z.cross(x);
        let mat = Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), Vec4::W);
        *self = Self::from_glam(mat);
        self
    }

    pub fn compose(
        &mut self,
        position: &Vector3,
        quaternion: &Quaternion,
        scale: &Vector3,
    ) -> &mut Self {
        let mat = Mat4::from_scale_rotation_translation(
            scale.to_glam(),
            quaternion.to_glam(),
            position.to_glam(),
        );
        *self = Self::from_glam(mat);
        self
    }

    pub fn decompose(
        &self,
        position: &mut Vector3,
        quaternion: &mut Quaternion,
        scale: &mut Vector3,
    ) -> &Self {
        let (s, r, t) = self.to_glam().to_scale_rotation_translation();
        position.set(t.x as f64, t.y as f64, t.z as f64);
        quaternion.set(r.x as f64, r.y as f64, r.z as f64, r.w as f64);
        scale.set(s.x as f64, s.y as f64, s.z as f64);
        self
    }

    pub fn copy(&mut self, m: &Matrix4) -> &mut Self {
        *self = *m;
        self
    }

    pub fn to_array(&self) -> [f64; 16] {
        self.elements
    }

    pub fn from_array(&mut self, arr: &[f64]) -> &mut Self {
        if arr.len() >= 16 {
            self.elements.copy_from_slice(&arr[..16]);
        }
        self
    }

    pub fn to_glam(&self) -> Mat4 {
        let mut arr = [0.0f32; 16];
        for (dst, &src) in arr.iter_mut().zip(&self.elements) {
            *dst = src as f32;
        }
        Mat4::from_cols_array(&arr)
    }

    pub fn from_glam(m: Mat4) -> Self {
        let arr = m.to_cols_array();
        let mut elements = [0.0f64; 16];
        for (dst, &src) in elements.iter_mut().zip(&arr) {
            *dst = src as f64;
        }
        Self { elements }
    }
}

/// Axis-aligned bounding box matching `THREE.Box3`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Box3 {
    pub min: Vector3,
    pub max: Vector3,
}

impl Default for Box3 {
    fn default() -> Self {
        Self {
            min: Vector3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
            max: Vector3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
}

impl Box3 {
    pub fn new(min: Vector3, max: Vector3) -> Self {
        Self { min, max }
    }

    pub fn set(&mut self, min: Vector3, max: Vector3) -> &mut Self {
        self.min = min;
        self.max = max;
        self
    }

    pub fn set_from_points(&mut self, points: &[Vector3]) -> &mut Self {
        *self = Self::default();
        for p in points {
            self.expand_by_point(p);
        }
        self
    }

    pub fn expand_by_point(&mut self, p: &Vector3) -> &mut Self {
        self.min.min(p);
        self.max.max(p);
        self
    }

    pub fn get_center(&self) -> Vector3 {
        if self.is_empty() {
            Vector3::default()
        } else {
            let mut c = self.min;
            c.add(&self.max).multiply_scalar(0.5);
            c
        }
    }

    pub fn get_size(&self) -> Vector3 {
        if self.is_empty() {
            Vector3::default()
        } else {
            let mut s = self.max;
            s.sub(&self.min);
            s
        }
    }

    pub fn is_empty(&self) -> bool {
        self.max.x < self.min.x || self.max.y < self.min.y || self.max.z < self.min.z
    }

    pub fn contains_point(&self, p: &Vector3) -> bool {
        p.x >= self.min.x
            && p.x <= self.max.x
            && p.y >= self.min.y
            && p.y <= self.max.y
            && p.z >= self.min.z
            && p.z <= self.max.z
    }

    pub fn intersects_box(&self, b: &Box3) -> bool {
        !(b.max.x < self.min.x
            || b.min.x > self.max.x
            || b.max.y < self.min.y
            || b.min.y > self.max.y
            || b.max.z < self.min.z
            || b.min.z > self.max.z)
    }

    pub fn union(&mut self, b: &Box3) -> &mut Self {
        self.min.min(&b.min);
        self.max.max(&b.max);
        self
    }
}

/// Bounding sphere matching `THREE.Sphere`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    pub center: Vector3,
    pub radius: f64,
}

impl Default for Sphere {
    fn default() -> Self {
        Self {
            center: Vector3::default(),
            radius: -1.0,
        }
    }
}

impl Sphere {
    pub fn new(center: Vector3, radius: f64) -> Self {
        Self { center, radius }
    }

    pub fn set(&mut self, center: Vector3, radius: f64) -> &mut Self {
        self.center = center;
        self.radius = radius;
        self
    }

    pub fn contains_point(&self, p: &Vector3) -> bool {
        self.radius >= 0.0 && p.distance_to_squared(&self.center) <= self.radius * self.radius
    }

    pub fn intersects_sphere(&self, s: &Sphere) -> bool {
        if self.radius < 0.0 || s.radius < 0.0 {
            return false;
        }
        let r = self.radius + s.radius;
        self.center.distance_to_squared(&s.center) <= r * r
    }
}

/// Infinite ray matching `THREE.Ray`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: Vector3,
    pub direction: Vector3,
}

impl Default for Ray {
    fn default() -> Self {
        Self {
            origin: Vector3::default(),
            direction: Vector3::new(0.0, 0.0, -1.0),
        }
    }
}

impl Ray {
    pub fn new(origin: Vector3, direction: Vector3) -> Self {
        Self { origin, direction }
    }

    pub fn at(&self, t: f64) -> Vector3 {
        let mut p = self.origin;
        p.add_scaled_vector(&self.direction, t);
        p
    }
}

/// Mathematical plane matching `THREE.Plane`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub normal: Vector3,
    pub constant: f64,
}

impl Default for Plane {
    fn default() -> Self {
        Self {
            normal: Vector3::new(1.0, 0.0, 0.0),
            constant: 0.0,
        }
    }
}

impl Plane {
    pub fn new(normal: Vector3, constant: f64) -> Self {
        Self { normal, constant }
    }

    pub fn set_from_normal_and_coplanar_point(
        &mut self,
        normal: &Vector3,
        point: &Vector3,
    ) -> &mut Self {
        self.normal = *normal;
        self.constant = -point.dot(normal);
        self
    }

    pub fn distance_to_point(&self, p: &Vector3) -> f64 {
        self.normal.dot(p) + self.constant
    }

    fn normalize(&mut self) -> &mut Self {
        let len = self.normal.length();
        if len > 0.0 {
            let inv = 1.0 / len;
            self.normal.multiply_scalar(inv);
            self.constant *= inv;
        }
        self
    }
}

/// View frustum defined by 6 planes matching `THREE.Frustum`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Frustum {
    pub planes: [Plane; 6],
}

impl Frustum {
    pub fn new(planes: [Plane; 6]) -> Self {
        Self { planes }
    }

    pub fn set_from_projection_matrix(&mut self, m: &Matrix4) -> &mut Self {
        let me = &m.elements;
        let (me0, me1, me2, me3) = (me[0], me[1], me[2], me[3]);
        let (me4, me5, me6, me7) = (me[4], me[5], me[6], me[7]);
        let (me8, me9, me10, me11) = (me[8], me[9], me[10], me[11]);
        let (me12, me13, me14, me15) = (me[12], me[13], me[14], me[15]);

        let raw = [
            Plane::new(Vector3::new(me3 - me0, me7 - me4, me11 - me8), me15 - me12),
            Plane::new(Vector3::new(me3 + me0, me7 + me4, me11 + me8), me15 + me12),
            Plane::new(Vector3::new(me3 + me1, me7 + me5, me11 + me9), me15 + me13),
            Plane::new(Vector3::new(me3 - me1, me7 - me5, me11 - me9), me15 - me13),
            Plane::new(Vector3::new(me3 - me2, me7 - me6, me11 - me10), me15 - me14),
            Plane::new(Vector3::new(me3 + me2, me7 + me6, me11 + me10), me15 + me14),
        ];
        for (dst, mut p) in self.planes.iter_mut().zip(raw) {
            p.normalize();
            *dst = p;
        }
        self
    }

    pub fn contains_point(&self, point: &Vector3) -> bool {
        self.planes
            .iter()
            .all(|p| p.distance_to_point(point) >= 0.0)
    }

    pub fn intersects_sphere(&self, sphere: &Sphere) -> bool {
        let neg_r = -sphere.radius;
        self.planes
            .iter()
            .all(|p| p.distance_to_point(&sphere.center) >= neg_r)
    }

    pub fn intersects_box(&self, b: &Box3) -> bool {
        for plane in &self.planes {
            let v = Vector3::new(
                if plane.normal.x > 0.0 {
                    b.max.x
                } else {
                    b.min.x
                },
                if plane.normal.y > 0.0 {
                    b.max.y
                } else {
                    b.min.y
                },
                if plane.normal.z > 0.0 {
                    b.max.z
                } else {
                    b.min.z
                },
            );
            if plane.distance_to_point(&v) < 0.0 {
                return false;
            }
        }
        true
    }
}

/// Raycast hit entry returned by [`Raycaster`].
#[derive(Debug, Clone, PartialEq)]
pub struct Intersection {
    pub distance: f64,
    pub point: Vector3,
    pub object_id: f64,
    pub object_name: String,
}

/// Raycasting utility matching `THREE.Raycaster`.
#[derive(Debug, Clone, PartialEq)]
pub struct Raycaster {
    pub ray: Ray,
    pub near: f64,
    pub far: f64,
}

impl Default for Raycaster {
    fn default() -> Self {
        Self::new()
    }
}

impl Raycaster {
    pub fn new() -> Self {
        Self {
            ray: Ray::default(),
            near: 0.0,
            far: f64::INFINITY,
        }
    }

    pub fn set(&mut self, origin: Vector3, direction: Vector3) -> &mut Self {
        self.ray.origin = origin;
        self.ray.direction = direction;
        self.ray.direction.normalize();
        self
    }

    pub fn set_from_camera(&mut self, coords: &Vector2, camera: &Camera) -> &mut Self {
        let mut origin = Vector3::default();
        origin.set_from_matrix_position(&camera.matrix_world);
        let mut inv_proj = camera.projection_matrix;
        inv_proj.invert();
        let mut target = Vector3::new(coords.x, coords.y, 0.5);
        target
            .apply_matrix4(&inv_proj)
            .apply_matrix4(&camera.matrix_world);
        let mut dir = target;
        dir.sub(&origin).normalize();
        self.ray.origin = origin;
        self.ray.direction = dir;
        self
    }

    pub fn intersect_object(&self, object: &Object3D, recursive: bool) -> Vec<Intersection> {
        let mut hits = Vec::new();
        self.collect_intersections(object, recursive, &mut hits);
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits
    }

    pub fn intersect_objects(&self, objects: &[Object3D], recursive: bool) -> Vec<Intersection> {
        let mut hits = Vec::new();
        for obj in objects {
            self.collect_intersections(obj, recursive, &mut hits);
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits
    }

    fn collect_intersections(
        &self,
        object: &Object3D,
        recursive: bool,
        hits: &mut Vec<Intersection>,
    ) {
        if !object.visible {
            return;
        }
        if object.geometry.is_some() {
            let mut center = Vector3::default();
            center.set_from_matrix_position(&object.matrix_world);
            let mut radius = 1.0;
            if let Some(geom) = &object.geometry {
                if let Some(bs) = geom.bounding_sphere {
                    center = bs.center;
                    center.apply_matrix4(&object.matrix_world);
                    radius = bs.radius.max(0.001)
                        * object
                            .scale
                            .x
                            .abs()
                            .max(object.scale.y.abs())
                            .max(object.scale.z.abs());
                } else {
                    let mut tmp = geom.clone();
                    let bs = tmp.compute_bounding_sphere();
                    center = bs.center;
                    center.apply_matrix4(&object.matrix_world);
                    radius = bs.radius.max(0.001)
                        * object
                            .scale
                            .x
                            .abs()
                            .max(object.scale.y.abs())
                            .max(object.scale.z.abs());
                }
            }
            if let Some(t) = ray_sphere_hit(&self.ray, &center, radius)
                && t >= self.near
                && t <= self.far
            {
                hits.push(Intersection {
                    distance: t,
                    point: self.ray.at(t),
                    object_id: object.id,
                    object_name: object.name.clone(),
                });
            }
        }
        if recursive {
            for child in &object.children {
                self.collect_intersections(child, true, hits);
            }
        }
    }
}

fn ray_sphere_hit(ray: &Ray, center: &Vector3, radius: f64) -> Option<f64> {
    let oc = ray.origin.to_glam() - center.to_glam();
    let d = ray.direction.to_glam().normalize_or_zero();
    let b = oc.dot(d);
    let c = oc.length_squared() - (radius * radius) as f32;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_disc = disc.sqrt();
    let t0 = -b - sqrt_disc;
    let t1 = -b + sqrt_disc;
    if t0 >= 0.0 {
        Some(t0 as f64)
    } else if t1 >= 0.0 {
        Some(t1 as f64)
    } else {
        None
    }
}

/// Linear/sRGB RGB color matching `THREE.Color`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThreeColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl Default for ThreeColor {
    fn default() -> Self {
        Self {
            r: 1.0,
            g: 1.0,
            b: 1.0,
        }
    }
}

impl From<u32> for ThreeColor {
    fn from(hex: u32) -> Self {
        Self::from_hex(hex)
    }
}

impl From<f64> for ThreeColor {
    fn from(hex: f64) -> Self {
        Self::from_hex(hex.max(0.0) as u32)
    }
}

impl From<Color> for ThreeColor {
    fn from(c: Color) -> Self {
        Self::new(c.r as f64 / 255.0, c.g as f64 / 255.0, c.b as f64 / 255.0)
    }
}

impl ThreeColor {
    pub fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: u32) -> Self {
        let mut c = Self::default();
        c.set_hex(hex);
        c
    }

    pub fn from_rgb(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    pub fn set_hex(&mut self, hex: u32) -> &mut Self {
        self.r = ((hex >> 16) & 0xff) as f64 / 255.0;
        self.g = ((hex >> 8) & 0xff) as f64 / 255.0;
        self.b = (hex & 0xff) as f64 / 255.0;
        self
    }

    pub fn set_rgb(&mut self, r: f64, g: f64, b: f64) -> &mut Self {
        self.r = r;
        self.g = g;
        self.b = b;
        self
    }

    pub fn get_hex(&self) -> u32 {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 16) | (g << 8) | b
    }

    pub fn lerp(&mut self, color: &ThreeColor, alpha: f64) -> &mut Self {
        self.r += (color.r - self.r) * alpha;
        self.g += (color.g - self.g) * alpha;
        self.b += (color.b - self.b) * alpha;
        self
    }

    pub fn to_style_color(&self) -> Color {
        Color::rgb(
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

/// Frame timer matching `THREE.Clock`.
#[derive(Debug, Clone, PartialEq)]
pub struct Clock {
    pub auto_start: bool,
    pub start_time: f64,
    pub old_time: f64,
    pub elapsed_time: f64,
    pub running: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Clock {
    pub fn new(auto_start: bool) -> Self {
        Self {
            auto_start,
            start_time: 0.0,
            old_time: 0.0,
            elapsed_time: 0.0,
            running: false,
        }
    }

    pub fn start(&mut self) {
        let now = now_ms();
        self.start_time = now;
        self.old_time = now;
        self.elapsed_time = 0.0;
        self.running = true;
    }

    pub fn stop(&mut self) {
        let _ = self.get_elapsed_time();
        self.running = false;
        self.auto_start = false;
    }

    pub fn get_delta(&mut self) -> f64 {
        let mut diff = 0.0;
        if self.auto_start && !self.running {
            self.start();
            return 0.0;
        }
        if self.running {
            let new_time = now_ms();
            diff = (new_time - self.old_time) / 1000.0;
            self.old_time = new_time;
            self.elapsed_time += diff;
        }
        diff
    }

    pub fn get_elapsed_time(&mut self) -> f64 {
        let _ = self.get_delta();
        self.elapsed_time
    }
}

/// Math helpers matching `THREE.MathUtils`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreeMathUtils;

impl ThreeMathUtils {
    pub fn deg_to_rad(degrees: f64) -> f64 {
        degrees * (PI / 180.0)
    }

    pub fn rad_to_deg(radians: f64) -> f64 {
        radians * (180.0 / PI)
    }

    pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
        value.max(min).min(max)
    }

    pub fn lerp(x: f64, y: f64, t: f64) -> f64 {
        (1.0 - t) * x + t * y
    }

    pub fn smoothstep(x: f64, min: f64, max: f64) -> f64 {
        if x <= min {
            return 0.0;
        }
        if x >= max {
            return 1.0;
        }
        let t = (x - min) / (max - min);
        t * t * (3.0 - 2.0 * t)
    }

    pub fn rand_float(low: f64, high: f64) -> f64 {
        low + math_random() * (high - low)
    }
}

// ---------------------------------------------------------------------------
// Buffer Attributes & Geometries
// ---------------------------------------------------------------------------

/// Typed vertex/index buffer attribute matching `THREE.BufferAttribute`.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferAttribute {
    pub array: Vec<f64>,
    pub item_size: f64,
    pub count: f64,
    pub normalized: bool,
    pub needs_update: bool,
}

impl BufferAttribute {
    pub fn new(array: Vec<f64>, item_size: f64) -> Self {
        let size = item_size.max(1.0);
        let count = (array.len() as f64 / size).floor();
        Self {
            array,
            item_size: size,
            count,
            normalized: false,
            needs_update: false,
        }
    }

    fn idx(&self, index: f64, offset: usize) -> usize {
        (index.max(0.0) as usize) * (self.item_size.max(1.0) as usize) + offset
    }

    pub fn get_x(&self, index: f64) -> f64 {
        self.array.get(self.idx(index, 0)).copied().unwrap_or(0.0)
    }

    pub fn get_y(&self, index: f64) -> f64 {
        self.array.get(self.idx(index, 1)).copied().unwrap_or(0.0)
    }

    pub fn get_z(&self, index: f64) -> f64 {
        self.array.get(self.idx(index, 2)).copied().unwrap_or(0.0)
    }

    pub fn get_w(&self, index: f64) -> f64 {
        self.array.get(self.idx(index, 3)).copied().unwrap_or(0.0)
    }

    pub fn set_x(&mut self, index: f64, x: f64) -> &mut Self {
        let i = self.idx(index, 0);
        if let Some(slot) = self.array.get_mut(i) {
            *slot = x;
        }
        self
    }

    pub fn set_y(&mut self, index: f64, y: f64) -> &mut Self {
        let i = self.idx(index, 1);
        if let Some(slot) = self.array.get_mut(i) {
            *slot = y;
        }
        self
    }

    pub fn set_z(&mut self, index: f64, z: f64) -> &mut Self {
        let i = self.idx(index, 2);
        if let Some(slot) = self.array.get_mut(i) {
            *slot = z;
        }
        self
    }

    pub fn set_w(&mut self, index: f64, w: f64) -> &mut Self {
        let i = self.idx(index, 3);
        if let Some(slot) = self.array.get_mut(i) {
            *slot = w;
        }
        self
    }

    pub fn set_xyz(&mut self, index: f64, x: f64, y: f64, z: f64) -> &mut Self {
        self.set_x(index, x);
        self.set_y(index, y);
        self.set_z(index, z)
    }
}

pub type Float32BufferAttribute = BufferAttribute;
pub type Uint16BufferAttribute = BufferAttribute;
pub type Uint32BufferAttribute = BufferAttribute;
pub type InstancedBufferAttribute = BufferAttribute;

/// Geometry container matching `THREE.BufferGeometry`.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferGeometry {
    pub id: f64,
    pub attributes: HashMap<String, BufferAttribute>,
    pub index: Option<BufferAttribute>,
    pub bounding_box: Option<Box3>,
    pub bounding_sphere: Option<Sphere>,
    pub source_primitive: Option<Geometry3D>,
    pub disposed: bool,
}

impl Default for BufferGeometry {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferGeometry {
    pub fn new() -> Self {
        Self {
            id: next_id(),
            attributes: HashMap::new(),
            index: None,
            bounding_box: None,
            bounding_sphere: None,
            source_primitive: None,
            disposed: false,
        }
    }

    fn from_vertices(
        verts: Vec<Vertex3D>,
        indices: Vec<u32>,
        primitive: Option<Geometry3D>,
    ) -> Self {
        let mut positions = Vec::with_capacity(verts.len() * 3);
        let mut normals = Vec::with_capacity(verts.len() * 3);
        let mut uvs = Vec::with_capacity(verts.len() * 2);
        for v in verts {
            positions.extend_from_slice(&[
                v.position[0] as f64,
                v.position[1] as f64,
                v.position[2] as f64,
            ]);
            normals.extend_from_slice(&[
                v.normal[0] as f64,
                v.normal[1] as f64,
                v.normal[2] as f64,
            ]);
            uvs.extend_from_slice(&[v.uv[0] as f64, v.uv[1] as f64]);
        }
        let mut g = Self::new();
        g.set_attribute("position", BufferAttribute::new(positions, 3.0));
        g.set_attribute("normal", BufferAttribute::new(normals, 3.0));
        g.set_attribute("uv", BufferAttribute::new(uvs, 2.0));
        if !indices.is_empty() {
            let idx_f: Vec<f64> = indices.into_iter().map(|i| i as f64).collect();
            g.set_index(BufferAttribute::new(idx_f, 1.0));
        }
        g.source_primitive = primitive;
        g
    }

    pub fn set_attribute(
        &mut self,
        name: impl Into<String>,
        attribute: BufferAttribute,
    ) -> &mut Self {
        self.attributes.insert(name.into(), attribute);
        self
    }

    pub fn get_attribute(&self, name: impl AsRef<str>) -> Option<&BufferAttribute> {
        self.attributes.get(name.as_ref())
    }

    pub fn delete_attribute(&mut self, name: impl AsRef<str>) -> Option<BufferAttribute> {
        self.attributes.remove(name.as_ref())
    }

    pub fn set_index(&mut self, index: BufferAttribute) -> &mut Self {
        self.index = Some(index);
        self
    }

    pub fn compute_vertex_normals(&mut self) {
        let Some(pos) = self.attributes.get("position").cloned() else {
            return;
        };
        let count = pos.count as usize;
        let mut normals = vec![Vec3::ZERO; count];

        let read_pos = |i: usize| -> Vec3 {
            Vec3::new(
                pos.get_x(i as f64) as f32,
                pos.get_y(i as f64) as f32,
                pos.get_z(i as f64) as f32,
            )
        };

        if let Some(idx) = &self.index {
            for tri in idx.array.as_chunks::<3>().0 {
                let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                if a < count && b < count && c < count {
                    let n = (read_pos(b) - read_pos(a)).cross(read_pos(c) - read_pos(a));
                    normals[a] += n;
                    normals[b] += n;
                    normals[c] += n;
                }
            }
        } else {
            for i in (0..count).step_by(3) {
                if i + 2 < count {
                    let n = (read_pos(i + 1) - read_pos(i)).cross(read_pos(i + 2) - read_pos(i));
                    normals[i] += n;
                    normals[i + 1] += n;
                    normals[i + 2] += n;
                }
            }
        }

        let mut out = Vec::with_capacity(count * 3);
        for n in normals {
            let u = n.normalize_or_zero();
            out.extend_from_slice(&[u.x as f64, u.y as f64, u.z as f64]);
        }
        self.set_attribute("normal", BufferAttribute::new(out, 3.0));
    }

    pub fn compute_bounding_box(&mut self) -> Box3 {
        let mut bb = Box3::default();
        if let Some(pos) = self.attributes.get("position") {
            let count = pos.count as usize;
            for i in 0..count {
                let p = Vector3::new(
                    pos.get_x(i as f64),
                    pos.get_y(i as f64),
                    pos.get_z(i as f64),
                );
                bb.expand_by_point(&p);
            }
        }
        self.bounding_box = Some(bb);
        bb
    }

    pub fn compute_bounding_sphere(&mut self) -> Sphere {
        let bb = self.compute_bounding_box();
        if bb.is_empty() {
            let s = Sphere::new(Vector3::default(), 0.0);
            self.bounding_sphere = Some(s);
            return s;
        }
        let center = bb.get_center();
        let mut max_r2 = 0.0f64;
        if let Some(pos) = self.attributes.get("position") {
            for i in 0..(pos.count as usize) {
                let p = Vector3::new(
                    pos.get_x(i as f64),
                    pos.get_y(i as f64),
                    pos.get_z(i as f64),
                );
                max_r2 = max_r2.max(center.distance_to_squared(&p));
            }
        }
        let s = Sphere::new(center, max_r2.sqrt());
        self.bounding_sphere = Some(s);
        s
    }

    fn apply_matrix4(&mut self, mat: &Matrix4) {
        if let Some(pos) = self.attributes.get_mut("position") {
            for i in 0..(pos.count as usize) {
                let mut v = Vector3::new(
                    pos.get_x(i as f64),
                    pos.get_y(i as f64),
                    pos.get_z(i as f64),
                );
                v.apply_matrix4(mat);
                pos.set_xyz(i as f64, v.x, v.y, v.z);
            }
            pos.needs_update = true;
        }
        self.source_primitive = None;
        self.bounding_box = None;
        self.bounding_sphere = None;
    }

    pub fn translate(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        let mut m = Matrix4::identity();
        m.make_translation(x, y, z);
        self.apply_matrix4(&m);
        self
    }

    pub fn rotate_x(&mut self, angle: f64) -> &mut Self {
        let mut m = Matrix4::identity();
        m.make_rotation_x(angle);
        self.apply_matrix4(&m);
        self
    }

    pub fn rotate_y(&mut self, angle: f64) -> &mut Self {
        let mut m = Matrix4::identity();
        m.make_rotation_y(angle);
        self.apply_matrix4(&m);
        self
    }

    pub fn rotate_z(&mut self, angle: f64) -> &mut Self {
        let mut m = Matrix4::identity();
        m.make_rotation_z(angle);
        self.apply_matrix4(&m);
        self
    }

    pub fn scale(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        let mut m = Matrix4::identity();
        m.make_scale(x, y, z);
        self.apply_matrix4(&m);
        self
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

pub struct BoxGeometry;
#[allow(clippy::new_ret_no_self)]
impl BoxGeometry {
    pub fn new(width: f64, height: f64, depth: f64) -> BufferGeometry {
        let (w, h, d) = (width as f32, height as f32, depth as f32);
        let (verts, idx) = build_box(w, h, d);
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Box {
                width: w,
                height: h,
                depth: d,
            }),
        )
    }
}

pub struct SphereGeometry;
#[allow(clippy::new_ret_no_self)]
impl SphereGeometry {
    pub fn new(radius: f64, width_segments: f64, height_segments: f64) -> BufferGeometry {
        let r = radius as f32;
        let ws = width_segments.max(3.0) as u32;
        let hs = height_segments.max(2.0) as u32;
        let (verts, idx) = build_sphere(r, ws, hs);
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Sphere {
                radius: r,
                width_segments: ws,
                height_segments: hs,
            }),
        )
    }
}

pub struct PlaneGeometry;
#[allow(clippy::new_ret_no_self)]
impl PlaneGeometry {
    pub fn new(width: f64, height: f64) -> BufferGeometry {
        let (w, h) = (width as f32, height as f32);
        let (verts, idx) = build_plane(w, h);
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Plane {
                width: w,
                height: h,
            }),
        )
    }
}

pub struct CylinderGeometry;
#[allow(clippy::new_ret_no_self)]
impl CylinderGeometry {
    pub fn new(
        radius_top: f64,
        radius_bottom: f64,
        height: f64,
        radial_segments: f64,
    ) -> BufferGeometry {
        let (rt, rb, h) = (radius_top as f32, radius_bottom as f32, height as f32);
        let segs = radial_segments.max(3.0) as u32;
        let (verts, idx) = build_cylinder(rt, rb, h, segs);
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Cylinder {
                radius_top: rt,
                radius_bottom: rb,
                height: h,
                radial_segments: segs,
            }),
        )
    }
}

pub struct TorusGeometry;
#[allow(clippy::new_ret_no_self)]
impl TorusGeometry {
    pub fn new(
        radius: f64,
        tube: f64,
        radial_segments: f64,
        tubular_segments: f64,
    ) -> BufferGeometry {
        let (r, t) = (radius as f32, tube as f32);
        let rs = radial_segments.max(3.0) as u32;
        let ts = tubular_segments.max(3.0) as u32;
        let (verts, idx) = build_torus(r, t, rs, ts);
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Torus {
                radius: r,
                tube: t,
                radial_segments: rs,
                tubular_segments: ts,
            }),
        )
    }
}

pub struct ConeGeometry;
#[allow(clippy::new_ret_no_self)]
impl ConeGeometry {
    pub fn new(radius: f64, height: f64, radial_segments: f64) -> BufferGeometry {
        CylinderGeometry::new(0.0, radius, height, radial_segments)
    }
}

pub struct CircleGeometry;
#[allow(clippy::new_ret_no_self)]
impl CircleGeometry {
    pub fn new(radius: f64, segments: f64) -> BufferGeometry {
        let r = radius.max(0.001);
        let segs = segments.max(3.0) as usize;
        let mut verts = Vec::with_capacity(segs + 2);
        verts.push(Vertex3D {
            position: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv: [0.5, 0.5],
        });
        for i in 0..=segs {
            let theta = (i as f64 / segs as f64) * TAU;
            let (s, c) = theta.sin_cos();
            verts.push(Vertex3D {
                position: [(r * c) as f32, (r * s) as f32, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [(0.5 + 0.5 * c) as f32, (0.5 + 0.5 * s) as f32],
            });
        }
        let mut idx = Vec::with_capacity(segs * 3);
        for i in 1..=segs as u32 {
            idx.extend_from_slice(&[0, i, i + 1]);
        }
        BufferGeometry::from_vertices(verts, idx, None)
    }
}

pub struct RingGeometry;
#[allow(clippy::new_ret_no_self)]
impl RingGeometry {
    pub fn new(inner_radius: f64, outer_radius: f64, theta_segments: f64) -> BufferGeometry {
        let r_in = inner_radius.max(0.0);
        let r_out = outer_radius.max(r_in + 0.001);
        let segs = theta_segments.max(3.0) as usize;
        let mut verts = Vec::with_capacity((segs + 1) * 2);
        for i in 0..=segs {
            let theta = (i as f64 / segs as f64) * TAU;
            let (s, c) = theta.sin_cos();
            verts.push(Vertex3D {
                position: [(r_in * c) as f32, (r_in * s) as f32, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [
                    (0.5 + 0.5 * c * r_in / r_out) as f32,
                    (0.5 + 0.5 * s * r_in / r_out) as f32,
                ],
            });
            verts.push(Vertex3D {
                position: [(r_out * c) as f32, (r_out * s) as f32, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [(0.5 + 0.5 * c) as f32, (0.5 + 0.5 * s) as f32],
            });
        }
        let mut idx = Vec::with_capacity(segs * 6);
        for i in 0..segs as u32 {
            let a = i * 2;
            idx.extend_from_slice(&[a, a + 1, a + 3, a, a + 3, a + 2]);
        }
        BufferGeometry::from_vertices(verts, idx, None)
    }
}

pub struct IcosahedronGeometry;
#[allow(clippy::new_ret_no_self)]
impl IcosahedronGeometry {
    pub fn new(radius: f64, detail: f64) -> BufferGeometry {
        let r = radius.max(0.001) as f32;
        let t = (1.0 + 5.0f32.sqrt()) * 0.5;
        let base_verts = [
            [-1.0, t, 0.0],
            [1.0, t, 0.0],
            [-1.0, -t, 0.0],
            [1.0, -t, 0.0],
            [0.0, -1.0, t],
            [0.0, 1.0, t],
            [0.0, -1.0, -t],
            [0.0, 1.0, -t],
            [t, 0.0, -1.0],
            [t, 0.0, 1.0],
            [-t, 0.0, -1.0],
            [-t, 0.0, 1.0],
        ]
        .map(|p| Vec3::from_array(p).normalize());

        let base_faces: [[usize; 3]; 20] = [
            [0, 11, 5],
            [0, 5, 1],
            [0, 1, 7],
            [0, 7, 10],
            [0, 10, 11],
            [1, 5, 9],
            [5, 11, 4],
            [11, 10, 2],
            [10, 7, 6],
            [7, 1, 8],
            [3, 9, 4],
            [3, 4, 2],
            [3, 2, 6],
            [3, 6, 8],
            [3, 8, 9],
            [4, 9, 5],
            [2, 4, 11],
            [6, 2, 10],
            [8, 6, 7],
            [9, 8, 1],
        ];

        let mut tris: Vec<[Vec3; 3]> = base_faces
            .iter()
            .map(|&[a, b, c]| [base_verts[a], base_verts[b], base_verts[c]])
            .collect();

        let subdivs = detail.clamp(0.0, 4.0) as usize;
        for _ in 0..subdivs {
            let mut next = Vec::with_capacity(tris.len() * 4);
            for [a, b, c] in tris {
                let ab = (a + b).normalize();
                let bc = (b + c).normalize();
                let ca = (c + a).normalize();
                next.push([a, ab, ca]);
                next.push([b, bc, ab]);
                next.push([c, ca, bc]);
                next.push([ab, bc, ca]);
            }
            tris = next;
        }

        let mut verts = Vec::with_capacity(tris.len() * 3);
        let mut idx = Vec::with_capacity(tris.len() * 3);
        for [a, b, c] in tris {
            for n in [a, b, c] {
                let p = n * r;
                let u = 0.5 + n.z.atan2(n.x) / std::f32::consts::TAU;
                let v = 0.5 - n.y.asin() / std::f32::consts::PI;
                idx.push(verts.len() as u32);
                verts.push(Vertex3D {
                    position: p.to_array(),
                    normal: n.to_array(),
                    uv: [u, v],
                });
            }
        }
        BufferGeometry::from_vertices(
            verts,
            idx,
            Some(Geometry3D::Sphere {
                radius: r,
                width_segments: 16,
                height_segments: 12,
            }),
        )
    }
}

pub struct InstancedBufferGeometry;
#[allow(clippy::new_ret_no_self)]
impl InstancedBufferGeometry {
    pub fn new() -> BufferGeometry {
        BufferGeometry::new()
    }
}

// ---------------------------------------------------------------------------
// Textures & RenderTargets
// ---------------------------------------------------------------------------

/// Texture descriptor matching `THREE.Texture`.
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub id: f64,
    pub width: f64,
    pub height: f64,
    pub depth: f64,
    pub data: Vec<u8>,
    pub format: f64,
    pub r#type: f64,
    pub min_filter: f64,
    pub mag_filter: f64,
    pub wrap_s: f64,
    pub wrap_t: f64,
    pub wrap_r: f64,
    pub color_space: String,
    pub flip_y: bool,
    pub generate_mipmaps: bool,
    pub needs_update: bool,
    pub disposed: bool,
}

impl Default for Texture {
    fn default() -> Self {
        Self::new()
    }
}

impl Texture {
    pub fn new() -> Self {
        Self {
            id: next_id(),
            width: 0.0,
            height: 0.0,
            depth: 1.0,
            data: Vec::new(),
            format: RGBA_FORMAT,
            r#type: UNSIGNED_BYTE_TYPE,
            min_filter: LINEAR_FILTER,
            mag_filter: LINEAR_FILTER,
            wrap_s: CLAMP_TO_EDGE_WRAPPING,
            wrap_t: CLAMP_TO_EDGE_WRAPPING,
            wrap_r: CLAMP_TO_EDGE_WRAPPING,
            color_space: NO_COLOR_SPACE.to_string(),
            flip_y: true,
            generate_mipmaps: true,
            needs_update: false,
            disposed: false,
        }
    }

    pub fn set_size(&mut self, width: f64, height: f64) {
        self.width = width.max(0.0);
        self.height = height.max(0.0);
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

pub struct DataTexture;
#[allow(clippy::new_ret_no_self)]
impl DataTexture {
    pub fn new(data: Vec<u8>, width: f64, height: f64, format: f64, r#type: f64) -> Texture {
        let mut t = Texture::new();
        t.data = data;
        t.width = width.max(0.0);
        t.height = height.max(0.0);
        t.format = format;
        t.r#type = r#type;
        t.flip_y = false;
        t.generate_mipmaps = false;
        t.min_filter = NEAREST_FILTER;
        t.mag_filter = NEAREST_FILTER;
        t
    }
}

pub struct Data3DTexture;
#[allow(clippy::new_ret_no_self)]
impl Data3DTexture {
    pub fn new(data: Vec<u8>, width: f64, height: f64, depth: f64) -> Texture {
        let mut t = Texture::new();
        t.data = data;
        t.width = width.max(0.0);
        t.height = height.max(0.0);
        t.depth = depth.max(1.0);
        t.flip_y = false;
        t.generate_mipmaps = false;
        t
    }
}

pub struct DataArrayTexture;
#[allow(clippy::new_ret_no_self)]
impl DataArrayTexture {
    pub fn new(data: Vec<u8>, width: f64, height: f64, depth: f64) -> Texture {
        Data3DTexture::new(data, width, height, depth)
    }
}

pub struct CanvasTexture;
#[allow(clippy::new_ret_no_self)]
impl CanvasTexture {
    pub fn new(canvas: &HTMLCanvasElement) -> Texture {
        let mut t = Texture::new();
        t.width = canvas.width;
        t.height = canvas.height;
        t.needs_update = true;
        t
    }
}

pub struct CubeTexture;
#[allow(clippy::new_ret_no_self)]
impl CubeTexture {
    pub fn new() -> Texture {
        let mut t = Texture::new();
        t.depth = 6.0;
        t
    }
}

pub struct DepthTexture;
#[allow(clippy::new_ret_no_self)]
impl DepthTexture {
    pub fn new(width: f64, height: f64) -> Texture {
        let mut t = Texture::new();
        t.width = width.max(0.0);
        t.height = height.max(0.0);
        t.format = DEPTH_FORMAT;
        t.r#type = UNSIGNED_INT_TYPE;
        t.flip_y = false;
        t.generate_mipmaps = false;
        t
    }
}

/// Offscreen render target matching `THREE.WebGLRenderTarget`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WebGLRenderTarget {
    pub id: f64,
    pub width: f64,
    pub height: f64,
    pub depth: f64,
    pub texture: Texture,
    pub disposed: bool,
}

impl WebGLRenderTarget {
    pub fn new(width: f64, height: f64, options: Value) -> Self {
        let mut texture = Texture::new();
        texture.width = width.max(0.0);
        texture.height = height.max(0.0);
        if let Some(fmt) = options.get("format").and_then(|v| v.as_f64()) {
            texture.format = fmt;
        }
        if let Some(ty) = options.get("type").and_then(|v| v.as_f64()) {
            texture.r#type = ty;
        }
        if let Some(min_f) = options.get("minFilter").and_then(|v| v.as_f64()) {
            texture.min_filter = min_f;
        }
        if let Some(mag_f) = options.get("magFilter").and_then(|v| v.as_f64()) {
            texture.mag_filter = mag_f;
        }
        let depth = options.get("depth").and_then(|v| v.as_f64()).unwrap_or(1.0);
        texture.depth = depth;
        Self {
            id: next_id(),
            width: width.max(0.0),
            height: height.max(0.0),
            depth,
            texture,
            disposed: false,
        }
    }

    pub fn set_size(&mut self, width: f64, height: f64) {
        self.width = width.max(0.0);
        self.height = height.max(0.0);
        self.texture.set_size(width, height);
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.texture.dispose();
    }
}

// ---------------------------------------------------------------------------
// Materials
// ---------------------------------------------------------------------------

/// Material configuration matching `THREE.Material` and subclasses.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub id: f64,
    pub material_type: String,
    pub name: String,
    pub color: ThreeColor,
    pub opacity: f64,
    pub transparent: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub side: f64,
    pub blending: f64,
    pub wireframe: bool,
    pub metalness: f64,
    pub roughness: f64,
    pub emissive: ThreeColor,
    pub vertex_shader: String,
    pub fragment_shader: String,
    pub uniforms: HashMap<String, Value>,
    pub visible: bool,
    pub needs_update: bool,
    pub disposed: bool,
    pub color_node: Option<Value>,
}

impl Default for Material {
    fn default() -> Self {
        Self::new(Value::Null)
    }
}

impl Material {
    pub fn new(params: Value) -> Self {
        let mut m = Self {
            id: next_id(),
            material_type: "Material".to_string(),
            name: String::new(),
            color: ThreeColor::default(),
            opacity: 1.0,
            transparent: false,
            depth_test: true,
            depth_write: true,
            side: FRONT_SIDE,
            blending: NORMAL_BLENDING,
            wireframe: false,
            metalness: 0.0,
            roughness: 1.0,
            emissive: ThreeColor::new(0.0, 0.0, 0.0),
            vertex_shader: String::new(),
            fragment_shader: String::new(),
            uniforms: HashMap::new(),
            visible: true,
            needs_update: false,
            disposed: false,
            color_node: None,
        };
        if let Some(obj) = params.as_object() {
            if let Some(name) = obj.get("name").and_then(|v| v.as_str()) {
                m.name = name.to_string();
            }
            if let Some(color) = obj.get("color").and_then(parse_color_value) {
                m.color = color;
            }
            if let Some(emissive) = obj.get("emissive").and_then(parse_color_value) {
                m.emissive = emissive;
            }
            if let Some(v) = obj.get("opacity").and_then(|v| v.as_f64()) {
                m.opacity = v;
            }
            if let Some(v) = obj.get("transparent").and_then(|v| v.as_bool()) {
                m.transparent = v;
            }
            if let Some(v) = obj
                .get("depthTest")
                .or_else(|| obj.get("depth_test"))
                .and_then(|v| v.as_bool())
            {
                m.depth_test = v;
            }
            if let Some(v) = obj
                .get("depthWrite")
                .or_else(|| obj.get("depth_write"))
                .and_then(|v| v.as_bool())
            {
                m.depth_write = v;
            }
            if let Some(v) = obj.get("side").and_then(|v| v.as_f64()) {
                m.side = v;
            }
            if let Some(v) = obj.get("blending").and_then(|v| v.as_f64()) {
                m.blending = v;
            }
            if let Some(v) = obj.get("wireframe").and_then(|v| v.as_bool()) {
                m.wireframe = v;
            }
            if let Some(v) = obj.get("metalness").and_then(|v| v.as_f64()) {
                m.metalness = v;
            }
            if let Some(v) = obj.get("roughness").and_then(|v| v.as_f64()) {
                m.roughness = v;
            }
            if let Some(v) = obj
                .get("vertexShader")
                .or_else(|| obj.get("vertex_shader"))
                .and_then(|v| v.as_str())
            {
                m.vertex_shader = v.to_string();
            }
            if let Some(v) = obj
                .get("fragmentShader")
                .or_else(|| obj.get("fragment_shader"))
                .and_then(|v| v.as_str())
            {
                m.fragment_shader = v.to_string();
            }
            if let Some(uniforms) = obj.get("uniforms").and_then(|v| v.as_object()) {
                for (k, v) in uniforms {
                    m.uniforms.insert(k.clone(), v.clone());
                }
            }
            if let Some(v) = obj.get("visible").and_then(|v| v.as_bool()) {
                m.visible = v;
            }
            if let Some(v) = obj
                .get("colorNode")
                .or_else(|| obj.get("color_node"))
                .filter(|v| !v.is_null())
            {
                m.color_node = Some(v.clone());
            }
        }
        m
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

fn parse_color_value(v: &Value) -> Option<ThreeColor> {
    if let Some(n) = v.as_u64() {
        return Some(ThreeColor::from_hex(n as u32));
    }
    if let Some(f) = v.as_f64() {
        return Some(ThreeColor::from_hex(f.max(0.0) as u32));
    }
    if let Some(s) = v.as_str() {
        let c = Color::from_hex(s)?;
        return Some(ThreeColor::from(c));
    }
    None
}

macro_rules! define_material_ctor {
    ($($name:ident),* $(,)?) => {
        $(
            pub struct $name;

            #[allow(clippy::new_ret_no_self)]
            impl $name {
                pub fn new(params: Value) -> Material {
                    let mut m = Material::new(params);
                    m.material_type = stringify!($name).to_string();
                    m
                }
            }
        )*
    };
}

define_material_ctor!(
    MeshBasicMaterial,
    MeshStandardMaterial,
    MeshPhysicalMaterial,
    MeshLambertMaterial,
    MeshPhongMaterial,
    ShaderMaterial,
    RawShaderMaterial,
    NodeMaterial,
    MeshBasicNodeMaterial,
    MeshStandardNodeMaterial,
    MeshPhysicalNodeMaterial,
    PointsMaterial,
    LineBasicMaterial,
    SpriteMaterial,
);

// ---------------------------------------------------------------------------
// Scene Graph, Lights, Cameras & Renderer
// ---------------------------------------------------------------------------

/// Light parameters attached to light [`Object3D`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct LightData {
    pub color: ThreeColor,
    pub ground_color: Option<ThreeColor>,
    pub intensity: f64,
    pub distance: f64,
    pub decay: f64,
    pub angle: f64,
    pub penumbra: f64,
}

/// Base scene graph node matching `THREE.Object3D`.
#[derive(Debug, Clone, PartialEq)]
pub struct Object3D {
    pub id: f64,
    pub name: String,
    pub object_type: String,
    pub position: Vector3,
    pub rotation: Euler,
    pub quaternion: Quaternion,
    pub scale: Vector3,
    pub matrix: Matrix4,
    pub matrix_world: Matrix4,
    pub visible: bool,
    pub render_order: f64,
    pub frustum_culled: bool,
    pub user_data: Value,
    pub children: Vec<Object3D>,
    pub geometry: Option<BufferGeometry>,
    pub material: Option<Material>,
    pub light: Option<LightData>,
}

impl Default for Object3D {
    fn default() -> Self {
        Self::new()
    }
}

impl Object3D {
    pub fn new() -> Self {
        Self {
            id: next_id(),
            name: String::new(),
            object_type: "Object3D".to_string(),
            position: Vector3::default(),
            rotation: Euler::default(),
            quaternion: Quaternion::identity(),
            scale: Vector3::new(1.0, 1.0, 1.0),
            matrix: Matrix4::identity(),
            matrix_world: Matrix4::identity(),
            visible: true,
            render_order: 0.0,
            frustum_culled: true,
            user_data: Value::Object(serde_json::Map::new()),
            children: Vec::new(),
            geometry: None,
            material: None,
            light: None,
        }
    }

    pub fn add(&mut self, child: impl Into<Object3D>) -> &mut Self {
        self.children.push(child.into());
        self
    }

    pub fn remove(&mut self, child_id: f64) -> &mut Self {
        self.children.retain(|c| c.id != child_id);
        self
    }

    pub fn clear(&mut self) -> &mut Self {
        self.children.clear();
        self
    }

    pub fn traverse(&self, f: &mut impl FnMut(&Object3D)) {
        f(self);
        for child in &self.children {
            child.traverse(f);
        }
    }

    pub fn update_matrix(&mut self) {
        if self.rotation.x != 0.0 || self.rotation.y != 0.0 || self.rotation.z != 0.0 {
            self.quaternion.set_from_euler(&self.rotation);
        }
        self.matrix
            .compose(&self.position, &self.quaternion, &self.scale);
    }

    pub fn update_matrix_world(&mut self) {
        self.update_matrix_world_with_parent(None);
    }

    fn update_matrix_world_with_parent(&mut self, parent: Option<&Matrix4>) {
        self.update_matrix();
        if let Some(p) = parent {
            self.matrix_world.multiply_matrices(p, &self.matrix);
        } else {
            self.matrix_world = self.matrix;
        }
        let world = self.matrix_world;
        for child in &mut self.children {
            child.update_matrix_world_with_parent(Some(&world));
        }
    }

    pub fn look_at(&mut self, target: &Vector3) {
        let mut m = Matrix4::identity();
        m.look_at(&self.position, target, &Vector3::new(0.0, 1.0, 0.0));
        self.quaternion.set_from_rotation_matrix(&m);
        self.rotation.set_from_quaternion(&self.quaternion);
    }

    pub fn get_world_position(&self) -> Vector3 {
        let mut p = Vector3::default();
        p.set_from_matrix_position(&self.matrix_world);
        p
    }

    pub fn get_world_quaternion(&self) -> Quaternion {
        let mut p = Vector3::default();
        let mut q = Quaternion::identity();
        let mut s = Vector3::new(1.0, 1.0, 1.0);
        self.matrix_world.decompose(&mut p, &mut q, &mut s);
        q
    }

    pub fn get_world_direction(&self) -> Vector3 {
        let q = self.get_world_quaternion();
        let mut dir = Vector3::new(0.0, 0.0, 1.0);
        dir.apply_quaternion(&q).normalize();
        dir
    }
}

pub struct Group;
#[allow(clippy::new_ret_no_self)]
impl Group {
    pub fn new() -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "Group".to_string();
        obj
    }
}

pub struct Mesh;
#[allow(clippy::new_ret_no_self)]
impl Mesh {
    pub fn new(geometry: BufferGeometry, material: Material) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "Mesh".to_string();
        obj.geometry = Some(geometry);
        obj.material = Some(material);
        obj
    }
}

pub struct Points;
#[allow(clippy::new_ret_no_self)]
impl Points {
    pub fn new(geometry: BufferGeometry, material: Material) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "Points".to_string();
        obj.geometry = Some(geometry);
        obj.material = Some(material);
        obj
    }
}

pub struct Line;
#[allow(clippy::new_ret_no_self)]
impl Line {
    pub fn new(geometry: BufferGeometry, material: Material) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "Line".to_string();
        obj.geometry = Some(geometry);
        obj.material = Some(material);
        obj
    }
}

pub struct LineSegments;
#[allow(clippy::new_ret_no_self)]
impl LineSegments {
    pub fn new(geometry: BufferGeometry, material: Material) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "LineSegments".to_string();
        obj.geometry = Some(geometry);
        obj.material = Some(material);
        obj
    }
}

pub struct Sprite;
#[allow(clippy::new_ret_no_self)]
impl Sprite {
    pub fn new(material: Material) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "Sprite".to_string();
        obj.geometry = Some(PlaneGeometry::new(1.0, 1.0));
        obj.material = Some(material);
        obj
    }
}

/// Instanced mesh matching `THREE.InstancedMesh`.
#[derive(Debug, Clone, PartialEq)]
pub struct InstancedMesh {
    pub object: Object3D,
    pub count: f64,
    pub instance_matrix: Vec<Matrix4>,
}

impl InstancedMesh {
    pub fn new(geometry: BufferGeometry, material: Material, count: f64) -> Self {
        let n = count.max(0.0) as usize;
        let mut object = Mesh::new(geometry, material);
        object.object_type = "InstancedMesh".to_string();
        Self {
            object,
            count: n as f64,
            instance_matrix: vec![Matrix4::identity(); n],
        }
    }

    pub fn set_matrix_at(&mut self, index: f64, matrix: &Matrix4) {
        let i = index.max(0.0) as usize;
        if let Some(slot) = self.instance_matrix.get_mut(i) {
            *slot = *matrix;
        }
    }

    pub fn get_matrix_at(&self, index: f64) -> Option<Matrix4> {
        self.instance_matrix.get(index.max(0.0) as usize).copied()
    }
}

impl Deref for InstancedMesh {
    type Target = Object3D;
    fn deref(&self) -> &Self::Target {
        &self.object
    }
}

impl DerefMut for InstancedMesh {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.object
    }
}

impl From<InstancedMesh> for Object3D {
    fn from(im: InstancedMesh) -> Self {
        im.object
    }
}

/// Scene root matching `THREE.Scene`, convertible to Rusty's native [`Scene3D`].
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub root: Object3D,
    pub background: Option<ThreeColor>,
    pub environment: Option<Texture>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        let mut root = Object3D::new();
        root.object_type = "Scene".to_string();
        Self {
            root,
            background: None,
            environment: None,
        }
    }

    /// Bridge this imperative Three.js scene into Rusty's native `wgpu` [`Scene3D`].
    pub fn to_scene_3d(&self, camera: &PerspectiveCamera) -> Scene3D {
        let pos = [
            camera.position.x as f32,
            camera.position.y as f32,
            camera.position.z as f32,
        ];
        let mut forward = Vector3::new(0.0, 0.0, -1.0);
        forward.apply_quaternion(&camera.quaternion);
        let target = [
            (camera.position.x + forward.x) as f32,
            (camera.position.y + forward.y) as f32,
            (camera.position.z + forward.z) as f32,
        ];

        let background = self
            .background
            .map(|c| c.to_style_color())
            .unwrap_or_else(|| Scene3D::default().background);

        let nodes = self
            .root
            .children
            .iter()
            .filter_map(object_to_scene_object)
            .collect();

        Scene3D {
            camera: Camera3D {
                fov_deg: camera.fov as f32,
                position: pos,
                target,
            },
            background,
            orbit_controls: true,
            nodes,
        }
    }
}

impl Deref for Scene {
    type Target = Object3D;
    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

impl DerefMut for Scene {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.root
    }
}

fn object_to_scene_object(obj: &Object3D) -> Option<SceneObject> {
    if !obj.visible {
        return None;
    }
    let pos = [
        obj.position.x as f32,
        obj.position.y as f32,
        obj.position.z as f32,
    ];
    let rot = [
        obj.rotation.x as f32,
        obj.rotation.y as f32,
        obj.rotation.z as f32,
    ];
    let scale = [obj.scale.x as f32, obj.scale.y as f32, obj.scale.z as f32];

    if let Some(light) = &obj.light {
        return match obj.object_type.as_str() {
            "AmbientLight" => Some(SceneObject::AmbientLight {
                color: light.color.to_style_color(),
                intensity: light.intensity as f32,
            }),
            "HemisphereLight" => {
                let c = match light.ground_color {
                    Some(g) => ThreeColor::new(
                        0.5 * (light.color.r + g.r),
                        0.5 * (light.color.g + g.g),
                        0.5 * (light.color.b + g.b),
                    ),
                    None => light.color,
                };
                Some(SceneObject::AmbientLight {
                    color: c.to_style_color(),
                    intensity: light.intensity as f32,
                })
            }
            "DirectionalLight" => Some(SceneObject::DirectionalLight {
                color: light.color.to_style_color(),
                intensity: light.intensity as f32,
                position: pos,
            }),
            "PointLight" | "SpotLight" => Some(SceneObject::PointLight {
                color: light.color.to_style_color(),
                intensity: light.intensity as f32,
                position: pos,
            }),
            _ => None,
        };
    }

    if let Some(geom) = &obj.geometry {
        let geometry = geom.source_primitive.clone().unwrap_or_else(|| {
            let mut tmp = geom.clone();
            let bb = tmp.compute_bounding_box();
            if bb.is_empty() {
                Geometry3D::Box {
                    width: 1.0,
                    height: 1.0,
                    depth: 1.0,
                }
            } else {
                let sz = bb.get_size();
                Geometry3D::Box {
                    width: (sz.x as f32).max(0.01),
                    height: (sz.y as f32).max(0.01),
                    depth: (sz.z as f32).max(0.01),
                }
            }
        });
        let material = match &obj.material {
            Some(m)
                if matches!(
                    m.material_type.as_str(),
                    "MeshBasicMaterial"
                        | "MeshBasicNodeMaterial"
                        | "PointsMaterial"
                        | "LineBasicMaterial"
                        | "SpriteMaterial"
                ) =>
            {
                Material3D::Basic {
                    color: m.color.to_style_color(),
                    wireframe: m.wireframe,
                }
            }
            Some(m) => Material3D::Standard {
                color: m.color.to_style_color(),
                roughness: m.roughness as f32,
                metalness: m.metalness as f32,
                wireframe: m.wireframe,
            },
            None => Material3D::Standard {
                color: Color::WHITE,
                roughness: 1.0,
                metalness: 0.0,
                wireframe: false,
            },
        };
        let mesh_node = SceneObject::Mesh {
            geometry,
            material,
            position: pos,
            rotation: rot,
            scale,
            spin: [0.0; 3],
        };
        if obj.children.is_empty() {
            return Some(mesh_node);
        }
        let mut children = Vec::with_capacity(obj.children.len() + 1);
        children.push(SceneObject::Mesh {
            geometry: match &mesh_node {
                SceneObject::Mesh { geometry, .. } => geometry.clone(),
                _ => unreachable!(),
            },
            material: match &mesh_node {
                SceneObject::Mesh { material, .. } => material.clone(),
                _ => unreachable!(),
            },
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
            spin: [0.0; 3],
        });
        children.extend(obj.children.iter().filter_map(object_to_scene_object));
        return Some(SceneObject::Group {
            position: pos,
            rotation: rot,
            scale,
            children,
        });
    }

    let children = obj
        .children
        .iter()
        .filter_map(object_to_scene_object)
        .collect();
    Some(SceneObject::Group {
        position: pos,
        rotation: rot,
        scale,
        children,
    })
}

// ---------------------------------------------------------------------------
// Lights
// ---------------------------------------------------------------------------

pub struct AmbientLight;
#[allow(clippy::new_ret_no_self)]
impl AmbientLight {
    pub fn new(color: impl Into<ThreeColor>, intensity: f64) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "AmbientLight".to_string();
        obj.light = Some(LightData {
            color: color.into(),
            ground_color: None,
            intensity,
            distance: 0.0,
            decay: 0.0,
            angle: 0.0,
            penumbra: 0.0,
        });
        obj
    }
}

pub struct DirectionalLight;
#[allow(clippy::new_ret_no_self)]
impl DirectionalLight {
    pub fn new(color: impl Into<ThreeColor>, intensity: f64) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "DirectionalLight".to_string();
        obj.position.set(0.0, 1.0, 0.0);
        obj.light = Some(LightData {
            color: color.into(),
            ground_color: None,
            intensity,
            distance: 0.0,
            decay: 0.0,
            angle: 0.0,
            penumbra: 0.0,
        });
        obj
    }
}

pub struct PointLight;
#[allow(clippy::new_ret_no_self)]
impl PointLight {
    pub fn new(
        color: impl Into<ThreeColor>,
        intensity: f64,
        distance: f64,
        decay: f64,
    ) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "PointLight".to_string();
        obj.light = Some(LightData {
            color: color.into(),
            ground_color: None,
            intensity,
            distance,
            decay,
            angle: 0.0,
            penumbra: 0.0,
        });
        obj
    }
}

pub struct HemisphereLight;
#[allow(clippy::new_ret_no_self)]
impl HemisphereLight {
    pub fn new(
        sky_color: impl Into<ThreeColor>,
        ground_color: impl Into<ThreeColor>,
        intensity: f64,
    ) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "HemisphereLight".to_string();
        obj.position.set(0.0, 1.0, 0.0);
        obj.light = Some(LightData {
            color: sky_color.into(),
            ground_color: Some(ground_color.into()),
            intensity,
            distance: 0.0,
            decay: 0.0,
            angle: 0.0,
            penumbra: 0.0,
        });
        obj
    }
}

pub struct SpotLight;
#[allow(clippy::new_ret_no_self)]
impl SpotLight {
    pub fn new(
        color: impl Into<ThreeColor>,
        intensity: f64,
        distance: f64,
        angle: f64,
        penumbra: f64,
        decay: f64,
    ) -> Object3D {
        let mut obj = Object3D::new();
        obj.object_type = "SpotLight".to_string();
        obj.light = Some(LightData {
            color: color.into(),
            ground_color: None,
            intensity,
            distance,
            decay,
            angle,
            penumbra,
        });
        obj
    }
}

// ---------------------------------------------------------------------------
// Cameras
// ---------------------------------------------------------------------------

/// Base camera matching `THREE.Camera`.
#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    pub position: Vector3,
    pub rotation: Euler,
    pub quaternion: Quaternion,
    pub scale: Vector3,
    pub matrix: Matrix4,
    pub matrix_world: Matrix4,
    pub matrix_world_inverse: Matrix4,
    pub projection_matrix: Matrix4,
    pub projection_matrix_inverse: Matrix4,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    pub fn new() -> Self {
        Self {
            position: Vector3::default(),
            rotation: Euler::default(),
            quaternion: Quaternion::identity(),
            scale: Vector3::new(1.0, 1.0, 1.0),
            matrix: Matrix4::identity(),
            matrix_world: Matrix4::identity(),
            matrix_world_inverse: Matrix4::identity(),
            projection_matrix: Matrix4::identity(),
            projection_matrix_inverse: Matrix4::identity(),
        }
    }

    pub fn update_matrix_world(&mut self) {
        self.matrix
            .compose(&self.position, &self.quaternion, &self.scale);
        self.matrix_world = self.matrix;
        self.matrix_world_inverse = self.matrix_world;
        self.matrix_world_inverse.invert();
    }

    pub fn look_at(&mut self, target: &Vector3) {
        let mut m = Matrix4::identity();
        m.look_at(&self.position, target, &Vector3::new(0.0, 1.0, 0.0));
        self.quaternion.set_from_rotation_matrix(&m);
        self.rotation.set_from_quaternion(&self.quaternion);
        self.update_matrix_world();
    }
}

/// Perspective projection camera matching `THREE.PerspectiveCamera`.
#[derive(Debug, Clone, PartialEq)]
pub struct PerspectiveCamera {
    pub camera: Camera,
    pub fov: f64,
    pub aspect: f64,
    pub near: f64,
    pub far: f64,
    pub zoom: f64,
}

impl PerspectiveCamera {
    pub fn new(fov: f64, aspect: f64, near: f64, far: f64) -> Self {
        let mut cam = Self {
            camera: Camera::new(),
            fov,
            aspect,
            near,
            far,
            zoom: 1.0,
        };
        cam.update_projection_matrix();
        cam
    }

    pub fn update_projection_matrix(&mut self) {
        let top = self.near * (ThreeMathUtils::deg_to_rad(0.5 * self.fov)).tan() / self.zoom;
        let height = 2.0 * top;
        let width = self.aspect * height;
        let left = -0.5 * width;
        self.camera.projection_matrix.make_perspective(
            left,
            left + width,
            top,
            top - height,
            self.near,
            self.far,
        );
        self.camera.projection_matrix_inverse = self.camera.projection_matrix;
        self.camera.projection_matrix_inverse.invert();
    }
}

impl Deref for PerspectiveCamera {
    type Target = Camera;
    fn deref(&self) -> &Self::Target {
        &self.camera
    }
}

impl DerefMut for PerspectiveCamera {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.camera
    }
}

/// Orthographic projection camera matching `THREE.OrthographicCamera`.
#[derive(Debug, Clone, PartialEq)]
pub struct OrthographicCamera {
    pub camera: Camera,
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub near: f64,
    pub far: f64,
    pub zoom: f64,
}

impl OrthographicCamera {
    pub fn new(left: f64, right: f64, top: f64, bottom: f64, near: f64, far: f64) -> Self {
        let mut cam = Self {
            camera: Camera::new(),
            left,
            right,
            top,
            bottom,
            near,
            far,
            zoom: 1.0,
        };
        cam.update_projection_matrix();
        cam
    }

    pub fn update_projection_matrix(&mut self) {
        let dx = (self.right - self.left) / (2.0 * self.zoom);
        let dy = (self.top - self.bottom) / (2.0 * self.zoom);
        let cx = (self.right + self.left) * 0.5;
        let cy = (self.top + self.bottom) * 0.5;
        self.camera.projection_matrix.make_orthographic(
            cx - dx,
            cx + dx,
            cy + dy,
            cy - dy,
            self.near,
            self.far,
        );
        self.camera.projection_matrix_inverse = self.camera.projection_matrix;
        self.camera.projection_matrix_inverse.invert();
    }
}

impl Deref for OrthographicCamera {
    type Target = Camera;
    fn deref(&self) -> &Self::Target {
        &self.camera
    }
}

impl DerefMut for OrthographicCamera {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.camera
    }
}

// ---------------------------------------------------------------------------
// WebGLRenderer
// ---------------------------------------------------------------------------

/// Imperative renderer bridge matching `THREE.WebGLRenderer`.
#[derive(Debug, Clone)]
pub struct WebGLRenderer {
    pub dom_element: HTMLCanvasElement,
    pub context: WebGL2RenderingContext,
    pub pixel_ratio: f64,
    pub width: f64,
    pub height: f64,
    pub clear_color: ThreeColor,
    pub clear_alpha: f64,
    pub tone_mapping: f64,
    pub tone_mapping_exposure: f64,
    pub auto_clear: bool,
    pub output_color_space: String,
    pub disposed: bool,
    pub backend: Value,
}

impl Default for WebGLRenderer {
    fn default() -> Self {
        Self::new(Value::Null)
    }
}

impl WebGLRenderer {
    pub fn new(params: Value) -> Self {
        let width = params
            .get("width")
            .and_then(|v| v.as_f64())
            .unwrap_or(720.0);
        let height = params
            .get("height")
            .and_then(|v| v.as_f64())
            .unwrap_or(480.0);
        Self {
            dom_element: HTMLCanvasElement {
                width,
                height,
                client_width: width,
                client_height: height,
                ..HTMLCanvasElement::default()
            },
            context: WebGL2RenderingContext::new(width, height),
            pixel_ratio: 1.0,
            width,
            height,
            clear_color: ThreeColor::new(0.0, 0.0, 0.0),
            clear_alpha: 1.0,
            tone_mapping: NO_TONE_MAPPING,
            tone_mapping_exposure: 1.0,
            auto_clear: true,
            output_color_space: SRGB_COLOR_SPACE.to_string(),
            disposed: false,
            backend: Value::Null,
        }
    }

    pub fn set_size(&mut self, width: f64, height: f64) {
        self.width = width.max(0.0);
        self.height = height.max(0.0);
        let bw = self.width * self.pixel_ratio;
        let bh = self.height * self.pixel_ratio;
        self.dom_element.width = bw;
        self.dom_element.height = bh;
        self.dom_element.client_width = self.width;
        self.dom_element.client_height = self.height;
        self.context.set_drawing_buffer_size(bw, bh);
        self.context.viewport(0.0, 0.0, bw, bh);
    }

    pub fn set_pixel_ratio(&mut self, dpr: f64) {
        self.pixel_ratio = dpr.max(0.01);
        self.set_size(self.width, self.height);
    }

    pub fn set_clear_color(&mut self, color: impl Into<ThreeColor>, alpha: f64) {
        self.clear_color = color.into();
        self.clear_alpha = alpha;
        self.context.clear_color(
            self.clear_color.r,
            self.clear_color.g,
            self.clear_color.b,
            self.clear_alpha,
        );
    }

    pub fn render(&mut self, scene: &mut Scene, camera: &mut PerspectiveCamera) {
        scene.update_matrix_world();
        camera.update_matrix_world();
        if self.auto_clear {
            self.context.clear_color(
                self.clear_color.r,
                self.clear_color.g,
                self.clear_color.b,
                self.clear_alpha,
            );
            self.context.clear(
                (WebGL2RenderingContext::COLOR_BUFFER_BIT as u32
                    | WebGL2RenderingContext::DEPTH_BUFFER_BIT as u32) as f64,
            );
        }
        scene.traverse(&mut |node| {
            if node.visible && node.geometry.is_some() {
                let count = node
                    .geometry
                    .as_ref()
                    .and_then(|g| g.get_attribute("position"))
                    .map(|a| a.count)
                    .unwrap_or(0.0);
                self.context
                    .draw_arrays(WebGL2RenderingContext::TRIANGLES, 0.0, count);
            }
        });
    }

    pub fn get_context(&self) -> WebGL2RenderingContext {
        self.context.clone()
    }

    /// Async initialization stub matching `THREE.WebGPURenderer.init()`.
    pub async fn init(&self) {}

    /// Render-target binding stub matching `THREE.WebGLRenderer.setRenderTarget`.
    pub fn set_render_target<T>(&self, _target: T) {}

    /// Async pixel readback stub matching `THREE.WebGPURenderer.readRenderTargetPixelsAsync`.
    pub async fn read_render_target_pixels_async<T>(
        &self,
        _target: T,
        _x: f64,
        _y: f64,
        width: f64,
        height: f64,
    ) -> crate::js_web::Uint8Array {
        let len = if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
        } else {
            0
        };
        crate::js_web::Uint8Array(vec![0.0; len])
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
    }
}

/// Alias matching `THREE.WebGPURenderer` backed by [`WebGLRenderer`].
pub type WebGPURenderer = WebGLRenderer;
