//! Lightweight Three.js Shading Language (`three/tsl`) runtime shims.
//!
//! Provides non-recursive node types and chainable builder functions so ported
//! Three.js WebGPU/TSL shader modules resolve cleanly.

use serde::{Deserialize, Serialize};
use serde_json::{Number, Value, json};

use crate::gpu::{ThreeColor, Vector2, Vector3, Vector4};

/// Shader graph node stub backed by a JSON payload.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TslNode {
    pub value: Value,
}

impl TslNode {
    pub fn new(val: Value) -> Self {
        Self { value: val }
    }

    pub fn from_f64(v: f64) -> Self {
        let value = Number::from_f64(v)
            .map(Value::Number)
            .unwrap_or(Value::Null);
        Self { value }
    }

    // 1-arg math, comparison, logical, assignment, and texture sampling ops.
    pub fn add<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn sub<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn mul<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn div<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn mod_<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn pow<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn min<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn max<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn step<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn dot<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn equal<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn not_equal<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn less_than<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn greater_than<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn less_than_equal<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn greater_than_equal<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn and<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn or<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn assign<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn add_assign<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn sub_assign<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn mul_assign<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn div_assign<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn sample<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn level<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn bias<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn context<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn bypass<T>(&self, _other: T) -> TslNode {
        self.clone()
    }
    pub fn element<T>(&self, _other: T) -> TslNode {
        self.clone()
    }

    // 2-arg ops.
    pub fn clamp<A, B>(&self, _lo: A, _hi: B) -> TslNode {
        self.clone()
    }
    pub fn mix<A, B>(&self, _b: A, _t: B) -> TslNode {
        self.clone()
    }
    pub fn smoothstep<A, B>(&self, _e0: A, _e1: B) -> TslNode {
        self.clone()
    }
    pub fn grad<A, B>(&self, _dx: A, _dy: B) -> TslNode {
        self.clone()
    }

    // 0-arg math, conversion, and node metadata ops.
    pub fn abs(&self) -> TslNode {
        self.clone()
    }
    pub fn floor(&self) -> TslNode {
        self.clone()
    }
    pub fn ceil(&self) -> TslNode {
        self.clone()
    }
    pub fn fract(&self) -> TslNode {
        self.clone()
    }
    pub fn round(&self) -> TslNode {
        self.clone()
    }
    pub fn sin(&self) -> TslNode {
        self.clone()
    }
    pub fn cos(&self) -> TslNode {
        self.clone()
    }
    pub fn tan(&self) -> TslNode {
        self.clone()
    }
    pub fn sqrt(&self) -> TslNode {
        self.clone()
    }
    pub fn exp(&self) -> TslNode {
        self.clone()
    }
    pub fn log(&self) -> TslNode {
        self.clone()
    }
    pub fn negate(&self) -> TslNode {
        self.clone()
    }
    pub fn one_minus(&self) -> TslNode {
        self.clone()
    }
    pub fn saturate(&self) -> TslNode {
        self.clone()
    }
    pub fn length(&self) -> TslNode {
        self.clone()
    }
    pub fn normalize(&self) -> TslNode {
        self.clone()
    }
    pub fn not(&self) -> TslNode {
        self.clone()
    }
    pub fn to_var(&self) -> TslNode {
        self.clone()
    }
    pub fn to_const(&self) -> TslNode {
        self.clone()
    }
    pub fn to_float(&self) -> TslNode {
        self.clone()
    }
    pub fn to_int(&self) -> TslNode {
        self.clone()
    }
    pub fn to_vec2(&self) -> TslNode {
        self.clone()
    }
    pub fn to_vec3(&self) -> TslNode {
        self.clone()
    }
    pub fn to_vec4(&self) -> TslNode {
        self.clone()
    }
    pub fn size(&self) -> TslNode {
        self.clone()
    }
}

impl From<f64> for TslNode {
    fn from(v: f64) -> Self {
        Self::from_f64(v)
    }
}

impl From<bool> for TslNode {
    fn from(v: bool) -> Self {
        Self::new(Value::Bool(v))
    }
}

impl From<String> for TslNode {
    fn from(v: String) -> Self {
        Self::new(Value::String(v))
    }
}

impl From<&str> for TslNode {
    fn from(v: &str) -> Self {
        Self::new(Value::String(v.to_string()))
    }
}

impl From<Value> for TslNode {
    fn from(v: Value) -> Self {
        Self::new(v)
    }
}

impl From<Vector2> for TslNode {
    fn from(v: Vector2) -> Self {
        Self::new(json!([v.x, v.y]))
    }
}

impl From<Vector3> for TslNode {
    fn from(v: Vector3) -> Self {
        Self::new(json!([v.x, v.y, v.z]))
    }
}

impl From<Vector4> for TslNode {
    fn from(v: Vector4) -> Self {
        Self::new(json!([v.x, v.y, v.z, v.w]))
    }
}

impl From<ThreeColor> for TslNode {
    fn from(c: ThreeColor) -> Self {
        Self::new(json!([c.r, c.g, c.b]))
    }
}

pub type UniformNode = TslNode;
pub type TextureNode = TslNode;
pub type Texture3DNode = TslNode;
pub type ShaderNodeObject = TslNode;

pub fn uniform<T>(_val: T) -> TslNode {
    TslNode::default()
}
pub fn float<T>(_val: T) -> TslNode {
    TslNode::default()
}
pub fn int<T>(_val: T) -> TslNode {
    TslNode::default()
}
pub fn uint<T>(_val: T) -> TslNode {
    TslNode::default()
}
pub fn tsl_bool<T>(_val: T) -> TslNode {
    TslNode::default()
}

pub fn tsl_vec2(_args: &[TslNode]) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec2_1<A>(_a: A) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec2_2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn vec2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}

pub fn tsl_vec3(_args: &[TslNode]) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec3_1<A>(_a: A) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec3_2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec3_3<A, B, C>(_a: A, _b: B, _c: C) -> TslNode {
    TslNode::default()
}
pub fn vec3<A, B, C>(_a: A, _b: B, _c: C) -> TslNode {
    TslNode::default()
}

pub fn tsl_vec4(_args: &[TslNode]) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec4_1<A>(_a: A) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec4_2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec4_3<A, B, C>(_a: A, _b: B, _c: C) -> TslNode {
    TslNode::default()
}
pub fn tsl_vec4_4<A, B, C, D>(_a: A, _b: B, _c: C, _d: D) -> TslNode {
    TslNode::default()
}
pub fn vec4<A, B, C, D>(_a: A, _b: B, _c: C, _d: D) -> TslNode {
    TslNode::default()
}

pub fn tsl_texture(_args: &[TslNode]) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture_1<A>(_a: A) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture_2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture_3<A, B, C>(_a: A, _b: B, _c: C) -> TslNode {
    TslNode::default()
}
pub fn texture<A, B>(_tex: A, _uv: B) -> TslNode {
    TslNode::default()
}

pub fn tsl_texture3d(_args: &[TslNode]) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture3d_1<A>(_a: A) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture3d_2<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn tsl_texture3d_3<A, B, C>(_a: A, _b: B, _c: C) -> TslNode {
    TslNode::default()
}
pub fn texture3_d<A, B>(_tex: A, _uvw: B) -> TslNode {
    TslNode::default()
}

pub fn select<A, B, C>(_cond: A, _a: B, _b: C) -> TslNode {
    TslNode::default()
}
pub fn if_<A, B>(_cond: A, _body: B) -> TslNode {
    TslNode::default()
}
pub fn fn_<F>(_f: F) -> TslNode {
    TslNode::default()
}
pub fn break_() -> TslNode {
    TslNode::default()
}
pub fn continue_() -> TslNode {
    TslNode::default()
}
pub fn loop_<A, B>(_spec: A, _body: B) -> TslNode {
    TslNode::default()
}

pub fn exp<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn log<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn floor<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn ceil<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn abs<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn sqrt<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn sin<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn cos<T>(_x: T) -> TslNode {
    TslNode::default()
}
pub fn pow<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn min<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn max<A, B>(_a: A, _b: B) -> TslNode {
    TslNode::default()
}
pub fn clamp<A, B, C>(_x: A, _lo: B, _hi: C) -> TslNode {
    TslNode::default()
}
pub fn mix<A, B, C>(_a: A, _b: B, _t: C) -> TslNode {
    TslNode::default()
}
pub fn step<A, B>(_edge: A, _x: B) -> TslNode {
    TslNode::default()
}
pub fn smoothstep<A, B, C>(_e0: A, _e1: B, _x: C) -> TslNode {
    TslNode::default()
}

pub fn attribute<A, B>(_name: A, _ty: B) -> TslNode {
    TslNode::default()
}
pub fn working_to_color_space<A, B>(_node: A, _space: B) -> TslNode {
    TslNode::default()
}
pub fn color_space_to_working<A, B>(_node: A, _space: B) -> TslNode {
    TslNode::default()
}
pub fn node_object<T>(_node: T) -> TslNode {
    TslNode::default()
}
pub fn tsl_position_local() -> TslNode {
    TslNode::default()
}
