use std::collections::HashSet;
use std::f32::consts::{PI, TAU};

use bytemuck::{Pod, Zeroable};

use crate::gpu::types::Geometry3D;

/// Interleaved 3D mesh vertex matching `SCENE3D_WGSL` input locations 0, 1, 2.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Vertex3D {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// Generate vertices and triangle indices for any [`Geometry3D`] variant.
pub fn build_mesh(geometry: &Geometry3D) -> (Vec<Vertex3D>, Vec<u32>) {
    match *geometry {
        Geometry3D::Box {
            width,
            height,
            depth,
        } => build_box(width, height, depth),
        Geometry3D::Sphere {
            radius,
            width_segments,
            height_segments,
        } => build_sphere(radius, width_segments, height_segments),
        Geometry3D::Plane { width, height } => build_plane(width, height),
        Geometry3D::Torus {
            radius,
            tube,
            radial_segments,
            tubular_segments,
        } => build_torus(radius, tube, radial_segments, tubular_segments),
        Geometry3D::Cylinder {
            radius_top,
            radius_bottom,
            height,
            radial_segments,
        } => build_cylinder(radius_top, radius_bottom, height, radial_segments),
    }
}

/// Convert a triangle index list into deduplicated line-segment indices for wireframe rendering.
pub fn wireframe_indices(tri_indices: &[u32]) -> Vec<u32> {
    let mut seen = HashSet::with_capacity(tri_indices.len());
    let mut lines = Vec::with_capacity(tri_indices.len() * 2);
    for tri in tri_indices.as_chunks::<3>().0 {
        let edges = [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])];
        for (a, b) in edges {
            let key = if a < b { (a, b) } else { (b, a) };
            if seen.insert(key) {
                lines.push(a);
                lines.push(b);
            }
        }
    }
    lines
}

/// Axis-aligned box centered at the origin with outward face normals.
pub fn build_box(width: f32, height: f32, depth: f32) -> (Vec<Vertex3D>, Vec<u32>) {
    let hx = width.max(0.001) * 0.5;
    let hy = height.max(0.001) * 0.5;
    let hz = depth.max(0.001) * 0.5;

    let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
        // +Z front
        (
            [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]],
            [0.0, 0.0, 1.0],
        ),
        // -Z back
        (
            [
                [hx, -hy, -hz],
                [-hx, -hy, -hz],
                [-hx, hy, -hz],
                [hx, hy, -hz],
            ],
            [0.0, 0.0, -1.0],
        ),
        // +X right
        (
            [[hx, -hy, hz], [hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz]],
            [1.0, 0.0, 0.0],
        ),
        // -X left
        (
            [
                [-hx, -hy, -hz],
                [-hx, -hy, hz],
                [-hx, hy, hz],
                [-hx, hy, -hz],
            ],
            [-1.0, 0.0, 0.0],
        ),
        // +Y top
        (
            [[-hx, hy, hz], [hx, hy, hz], [hx, hy, -hz], [-hx, hy, -hz]],
            [0.0, 1.0, 0.0],
        ),
        // -Y bottom
        (
            [
                [-hx, -hy, -hz],
                [hx, -hy, -hz],
                [hx, -hy, hz],
                [-hx, -hy, hz],
            ],
            [0.0, -1.0, 0.0],
        ),
    ];

    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);

    for (corners, normal) in faces {
        let base = vertices.len() as u32;
        for (pos, uv) in corners.into_iter().zip(uvs) {
            vertices.push(Vertex3D {
                position: pos,
                normal,
                uv,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    (vertices, indices)
}

/// UV sphere centered at the origin with outward unit normals.
pub fn build_sphere(
    radius: f32,
    width_segments: u32,
    height_segments: u32,
) -> (Vec<Vertex3D>, Vec<u32>) {
    let r = radius.max(0.001);
    let ws = width_segments.max(3);
    let hs = height_segments.max(2);
    let stride = ws + 1;

    let mut vertices = Vec::with_capacity(((hs + 1) * stride) as usize);
    let mut indices = Vec::with_capacity((hs * ws * 6) as usize);

    for iy in 0..=hs {
        let v = iy as f32 / hs as f32;
        let phi = v * PI;
        let sin_phi = phi.sin();
        let cos_phi = phi.cos();

        for ix in 0..=ws {
            let u = ix as f32 / ws as f32;
            let theta = u * TAU;
            let nx = -sin_phi * theta.cos();
            let ny = cos_phi;
            let nz = sin_phi * theta.sin();

            vertices.push(Vertex3D {
                position: [nx * r, ny * r, nz * r],
                normal: [nx, ny, nz],
                uv: [u, 1.0 - v],
            });
        }
    }

    for iy in 0..hs {
        for ix in 0..ws {
            let a = iy * stride + ix;
            let b = (iy + 1) * stride + ix;
            let c = (iy + 1) * stride + ix + 1;
            let d = iy * stride + ix + 1;

            if iy != 0 {
                indices.extend_from_slice(&[a, b, d]);
            }
            if iy != hs - 1 {
                indices.extend_from_slice(&[b, c, d]);
            }
        }
    }

    (vertices, indices)
}

/// Flat XY plane centered at the origin facing +Z.
pub fn build_plane(width: f32, height: f32) -> (Vec<Vertex3D>, Vec<u32>) {
    let hx = width.max(0.001) * 0.5;
    let hy = height.max(0.001) * 0.5;
    let normal = [0.0, 0.0, 1.0];
    let vertices = vec![
        Vertex3D {
            position: [-hx, -hy, 0.0],
            normal,
            uv: [0.0, 0.0],
        },
        Vertex3D {
            position: [hx, -hy, 0.0],
            normal,
            uv: [1.0, 0.0],
        },
        Vertex3D {
            position: [hx, hy, 0.0],
            normal,
            uv: [1.0, 1.0],
        },
        Vertex3D {
            position: [-hx, hy, 0.0],
            normal,
            uv: [0.0, 1.0],
        },
    ];
    let indices = vec![0, 1, 2, 0, 2, 3];
    (vertices, indices)
}

/// Torus centered at the origin lying in the XZ plane with outward unit normals.
pub fn build_torus(
    radius: f32,
    tube: f32,
    radial_segments: u32,
    tubular_segments: u32,
) -> (Vec<Vertex3D>, Vec<u32>) {
    let major = radius.max(0.001);
    let minor = tube.max(0.001);
    let rs = radial_segments.max(3);
    let ts = tubular_segments.max(3);
    let stride = rs + 1;

    let mut vertices = Vec::with_capacity(((ts + 1) * stride) as usize);
    let mut indices = Vec::with_capacity((ts * rs * 6) as usize);

    for i in 0..=ts {
        let u = i as f32 / ts as f32;
        let phi = u * TAU;
        let cos_phi = phi.cos();
        let sin_phi = phi.sin();

        for j in 0..=rs {
            let v = j as f32 / rs as f32;
            let theta = v * TAU;
            let cos_theta = theta.cos();
            let sin_theta = theta.sin();

            let radial = major + minor * cos_theta;
            let px = radial * cos_phi;
            let py = minor * sin_theta;
            let pz = radial * sin_phi;

            let nx = cos_theta * cos_phi;
            let ny = sin_theta;
            let nz = cos_theta * sin_phi;

            vertices.push(Vertex3D {
                position: [px, py, pz],
                normal: [nx, ny, nz],
                uv: [u, v],
            });
        }
    }

    for i in 0..ts {
        for j in 0..rs {
            let a = i * stride + j;
            let b = i * stride + j + 1;
            let c = (i + 1) * stride + j + 1;
            let d = (i + 1) * stride + j;
            indices.extend_from_slice(&[a, b, d, b, c, d]);
        }
    }

    (vertices, indices)
}

/// Cylinder (or truncated cone) centered at the origin along the Y axis with end caps.
pub fn build_cylinder(
    radius_top: f32,
    radius_bottom: f32,
    height: f32,
    radial_segments: u32,
) -> (Vec<Vertex3D>, Vec<u32>) {
    let rt = radius_top.max(0.0);
    let rb = radius_bottom.max(0.0);
    let h = height.max(0.001);
    let hh = h * 0.5;
    let segs = radial_segments.max(3);

    let mut vertices = Vec::with_capacity(((segs + 1) * 4 + 2) as usize);
    let mut indices = Vec::with_capacity((segs * 12) as usize);

    // Side wall
    let slope = (rb - rt) / h;
    let side_base = vertices.len() as u32;
    for i in 0..=segs {
        let u = i as f32 / segs as f32;
        let theta = u * TAU;
        let sin_t = theta.sin();
        let cos_t = theta.cos();
        let len = (sin_t * sin_t + slope * slope + cos_t * cos_t)
            .sqrt()
            .max(1e-6);
        let normal = [sin_t / len, slope / len, cos_t / len];

        vertices.push(Vertex3D {
            position: [rt * sin_t, hh, rt * cos_t],
            normal,
            uv: [u, 1.0],
        });
        vertices.push(Vertex3D {
            position: [rb * sin_t, -hh, rb * cos_t],
            normal,
            uv: [u, 0.0],
        });
    }

    for i in 0..segs {
        let a = side_base + i * 2;
        let b = a + 1;
        let d = a + 2;
        let c = a + 3;
        indices.extend_from_slice(&[a, b, d, b, c, d]);
    }

    // Top cap
    if rt > 1e-5 {
        let center_idx = vertices.len() as u32;
        vertices.push(Vertex3D {
            position: [0.0, hh, 0.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.5, 0.5],
        });
        for i in 0..=segs {
            let theta = (i as f32 / segs as f32) * TAU;
            let sin_t = theta.sin();
            let cos_t = theta.cos();
            vertices.push(Vertex3D {
                position: [rt * sin_t, hh, rt * cos_t],
                normal: [0.0, 1.0, 0.0],
                uv: [0.5 + 0.5 * sin_t, 0.5 + 0.5 * cos_t],
            });
        }
        for i in 0..segs {
            indices.extend_from_slice(&[center_idx, center_idx + 1 + i, center_idx + 2 + i]);
        }
    }

    // Bottom cap
    if rb > 1e-5 {
        let center_idx = vertices.len() as u32;
        vertices.push(Vertex3D {
            position: [0.0, -hh, 0.0],
            normal: [0.0, -1.0, 0.0],
            uv: [0.5, 0.5],
        });
        for i in 0..=segs {
            let theta = (i as f32 / segs as f32) * TAU;
            let sin_t = theta.sin();
            let cos_t = theta.cos();
            vertices.push(Vertex3D {
                position: [rb * sin_t, -hh, rb * cos_t],
                normal: [0.0, -1.0, 0.0],
                uv: [0.5 + 0.5 * sin_t, 0.5 - 0.5 * cos_t],
            });
        }
        for i in 0..segs {
            indices.extend_from_slice(&[center_idx, center_idx + 2 + i, center_idx + 1 + i]);
        }
    }

    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_mesh(verts: &[Vertex3D], indices: &[u32]) {
        assert!(!verts.is_empty());
        assert!(!indices.is_empty());
        assert_eq!(indices.len() % 3, 0);
        for v in verts {
            let nlen =
                (v.normal[0] * v.normal[0] + v.normal[1] * v.normal[1] + v.normal[2] * v.normal[2])
                    .sqrt();
            assert!((nlen - 1.0).abs() < 1e-3, "non-unit normal: {:?}", v.normal);
        }
        for &idx in indices {
            assert!((idx as usize) < verts.len());
        }
    }

    #[test]
    fn procedural_primitives_produce_unit_normals_and_valid_indices() {
        let geometries = [
            Geometry3D::Box {
                width: 2.0,
                height: 1.5,
                depth: 1.0,
            },
            Geometry3D::Sphere {
                radius: 1.0,
                width_segments: 16,
                height_segments: 12,
            },
            Geometry3D::Plane {
                width: 4.0,
                height: 4.0,
            },
            Geometry3D::Torus {
                radius: 1.0,
                tube: 0.35,
                radial_segments: 12,
                tubular_segments: 24,
            },
            Geometry3D::Cylinder {
                radius_top: 0.6,
                radius_bottom: 1.0,
                height: 2.0,
                radial_segments: 16,
            },
        ];

        for geom in geometries {
            let (verts, indices) = build_mesh(&geom);
            assert_valid_mesh(&verts, &indices);
        }
    }
}
