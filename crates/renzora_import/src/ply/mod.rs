//! PLY → GLB converter. The file itself is read by [`reader`], which has no
//! dependencies.

pub mod reader;

use std::path::Path;

use crate::convert::{ConvertedGlb, ImportError};
use crate::glb_build::build_glb;
use crate::settings::{ImportSettings, UpAxis};

/// One vertex, gathered from the `vertex` element's columns.
#[derive(Default)]
struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    nx: f32,
    ny: f32,
    nz: f32,
    u: f32,
    v: f32,
}

pub fn convert(path: &Path, settings: &ImportSettings) -> Result<ConvertedGlb, ImportError> {
    let bytes = std::fs::read(path)?;
    let ply = reader::parse(&bytes).map_err(ImportError::ParseError)?;

    let element = ply
        .element("vertex")
        .filter(|v| v.count > 0)
        .ok_or_else(|| ImportError::ParseError("PLY file contains no vertices".into()))?;
    let (Some(xs), Some(ys), Some(zs)) =
        (element.scalar("x"), element.scalar("y"), element.scalar("z"))
    else {
        return Err(ImportError::ParseError("PLY vertices have no x/y/z position".into()));
    };
    let normal_columns = (element.scalar("nx"), element.scalar("ny"), element.scalar("nz"));
    // Exporters disagree on what to call texture coordinates.
    let us = element.scalar_any(&["s", "u", "texture_u"]);
    let vs = element.scalar_any(&["t", "v", "texture_v"]);
    let vertices: Vec<Vertex> = (0..element.count)
        .map(|i| {
            let (nx, ny, nz) = match normal_columns {
                (Some(nx), Some(ny), Some(nz)) => (nx[i], ny[i], nz[i]),
                _ => (0.0, 0.0, 0.0),
            };
            Vertex {
                x: xs[i],
                y: ys[i],
                z: zs[i],
                nx,
                ny,
                nz,
                u: us.map_or(0.0, |c| c[i]),
                v: vs.map_or(0.0, |c| c[i]),
            }
        })
        .collect();

    let mut warnings = Vec::new();

    // Faces as index lists. An index past the last vertex would reach the GLB
    // builder and fail there with nothing pointing back at the file, so a face
    // that has one is dropped here with a warning.
    let mut faces: Vec<Vec<u32>> = Vec::new();
    if let Some(list) = ply
        .element("face")
        .and_then(|f| f.list_any(&["vertex_indices", "vertex_index"]))
    {
        let mut dropped = 0usize;
        for i in 0..list.len() {
            let face: Option<Vec<u32>> = list
                .get(i)
                .iter()
                .map(|&idx| (idx >= 0.0 && (idx as usize) < vertices.len()).then_some(idx as u32))
                .collect();
            match face {
                Some(face) => faces.push(face),
                None => dropped += 1,
            }
        }
        if dropped > 0 {
            warnings.push(format!("PLY had {dropped} faces pointing at missing vertices; they were skipped"));
        }
    }

    // Build flat arrays
    let mut positions = Vec::with_capacity(vertices.len() * 3);
    let mut normals = Vec::with_capacity(vertices.len() * 3);
    let mut texcoords = Vec::with_capacity(vertices.len() * 2);

    let has_normals = vertices
        .iter()
        .any(|v| v.nx != 0.0 || v.ny != 0.0 || v.nz != 0.0);

    for vert in &vertices {
        let (x, mut y, mut z) = (
            vert.x * settings.scale,
            vert.y * settings.scale,
            vert.z * settings.scale,
        );

        if settings.up_axis == UpAxis::ZUp {
            let tmp = y;
            y = z;
            z = -tmp;
        }

        positions.extend_from_slice(&[x, y, z]);

        if has_normals {
            let (nx, mut ny, mut nz) = (vert.nx, vert.ny, vert.nz);
            if settings.up_axis == UpAxis::ZUp {
                let tmp = ny;
                ny = nz;
                nz = -tmp;
            }
            normals.extend_from_slice(&[nx, ny, nz]);
        }

        let tv = if settings.flip_uvs {
            1.0 - vert.v
        } else {
            vert.v
        };
        texcoords.extend_from_slice(&[vert.u, tv]);
    }

    // Build indices — triangulate faces (fan triangulation)
    let mut indices = Vec::new();

    if faces.is_empty() {
        // Point cloud — no faces, create sequential indices as points
        // For GLB we still need triangles, so skip or warn
        warnings.push("PLY has no face data: point cloud imported as degenerate triangles".into());
        for i in (0..vertices.len()).step_by(3) {
            if i + 2 < vertices.len() {
                indices.extend_from_slice(&[i as u32, (i + 1) as u32, (i + 2) as u32]);
            }
        }
    } else {
        for vi in &faces {
            if vi.len() < 3 {
                continue;
            }
            // Fan triangulation
            for i in 1..vi.len() - 1 {
                indices.extend_from_slice(&[vi[0], vi[i], vi[i + 1]]);
            }
        }
    }

    // Generate normals if needed
    if !has_normals && settings.generate_normals {
        normals = generate_normals_from_positions(&positions, &indices);
    } else if !has_normals {
        normals = vec![0.0; vertices.len() * 3];
    }

    let glb_bytes = build_glb(
        &positions,
        &normals,
        &texcoords,
        &indices,
        &crate::glb_build::MaterialBundle::default(),
    )?;

    Ok(ConvertedGlb {
        glb_bytes,
        warnings,
    })
}

fn generate_normals_from_positions(positions: &[f32], indices: &[u32]) -> Vec<f32> {
    let vert_count = positions.len() / 3;
    let mut normals = vec![0.0f32; vert_count * 3];

    for tri in indices.chunks(3) {
        if tri.len() < 3 {
            break;
        }
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);

        let p0 = &positions[i0 * 3..i0 * 3 + 3];
        let p1 = &positions[i1 * 3..i1 * 3 + 3];
        let p2 = &positions[i2 * 3..i2 * 3 + 3];

        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];

        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];

        for &idx in &[i0, i1, i2] {
            normals[idx * 3] += n[0];
            normals[idx * 3 + 1] += n[1];
            normals[idx * 3 + 2] += n[2];
        }
    }

    for i in 0..vert_count {
        let x = normals[i * 3];
        let y = normals[i * 3 + 1];
        let z = normals[i * 3 + 2];
        let len = (x * x + y * y + z * z).sqrt();
        if len > 1e-8 {
            normals[i * 3] /= len;
            normals[i * 3 + 1] /= len;
            normals[i * 3 + 2] /= len;
        } else {
            normals[i * 3 + 1] = 1.0;
        }
    }

    normals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_from_single_triangle_point_up_z() {
        // CCW triangle in the XY plane → +Z normal at every vertex.
        let positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let indices = [0u32, 1, 2];
        let normals = generate_normals_from_positions(&positions, &indices);
        assert_eq!(normals.len(), 9);
        for v in 0..3 {
            assert!((normals[v * 3]).abs() < 1e-6);
            assert!((normals[v * 3 + 1]).abs() < 1e-6);
            assert!((normals[v * 3 + 2] - 1.0).abs() < 1e-6, "vertex {} z", v);
        }
    }

    #[test]
    fn normals_are_unit_length() {
        // Two triangles sharing an edge (a quad) — shared verts still normalize.
        let positions = [
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0,
        ];
        let indices = [0u32, 1, 2, 0, 2, 3];
        let normals = generate_normals_from_positions(&positions, &indices);
        for v in 0..4 {
            let (x, y, z) = (normals[v * 3], normals[v * 3 + 1], normals[v * 3 + 2]);
            let len = (x * x + y * y + z * z).sqrt();
            assert!((len - 1.0).abs() < 1e-5, "vertex {} len {}", v, len);
        }
    }

    #[test]
    fn unreferenced_vertex_falls_back_to_up() {
        let positions = [0.0, 0.0, 0.0];
        let indices: [u32; 0] = [];
        let normals = generate_normals_from_positions(&positions, &indices);
        assert_eq!(normals, vec![0.0, 1.0, 0.0]);
    }
}
