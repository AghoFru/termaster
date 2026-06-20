use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::world::WorldPos;
use color_eyre::eyre::WrapErr;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Mesh {
    center: WorldPos,
}

impl Mesh {
    pub fn from_obj(
        path: impl AsRef<Path>,
        center: WorldPos,
        scale: f32,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> color_eyre::Result<Self> {
        let obj = ObjMesh::load(path)?;

        if obj.vertices.is_empty() {
            return Err(color_eyre::eyre::eyre!("OBJ mesh has no vertices"));
        }

        let base = point_pool.world_x.len();
        let (source_center, source_scale) = obj.bounds_transform();

        for vertex in &obj.vertices {
            point_pool.add_point(WorldPos::new(
                center.x + (vertex.x - source_center.x) * source_scale * scale,
                center.y + (vertex.y - source_center.y) * source_scale * scale,
                center.z + (vertex.z - source_center.z) * source_scale * scale,
            ));
        }

        for face in &obj.faces {
            if face.len() < 2 {
                continue;
            }

            if triangle_render_mode == TriangleRenderMode::Outline {
                for i in 0..face.len() {
                    edge_pool.add_edge(base + face[i], base + face[(i + 1) % face.len()]);
                }
            }

            if face.len() < 3 {
                continue;
            }

            for i in 1..face.len() - 1 {
                triangle_pool.add_triangle(
                    base + face[0],
                    base + face[i],
                    base + face[i + 1],
                    triangle_render_mode,
                );
            }
        }

        return Ok(Self { center });
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}

struct ObjMesh {
    vertices: Vec<WorldPos>,
    faces: Vec<Vec<usize>>,
}

impl ObjMesh {
    fn load(path: impl AsRef<Path>) -> color_eyre::Result<Self> {
        let path = resolve_mesh_path(path.as_ref());
        let contents = std::fs::read_to_string(&path)
            .wrap_err_with(|| format!("failed to read OBJ mesh at {}", path.display()))?;
        let mut vertices = Vec::new();
        let mut faces = Vec::new();

        for (line_index, line) in contents.lines().enumerate() {
            let line = line.trim();

            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            let mut parts = line.split_whitespace();
            let Some(kind) = parts.next() else {
                continue;
            };

            match kind {
                "v" => {
                    let x = parse_f32(parts.next(), &path, line_index, "x")?;
                    let y = parse_f32(parts.next(), &path, line_index, "y")?;
                    let z = parse_f32(parts.next(), &path, line_index, "z")?;
                    vertices.push(WorldPos::new(x, y, z));
                }
                "f" => {
                    let mut face = Vec::new();

                    for part in parts {
                        face.push(parse_obj_index(part, vertices.len(), &path, line_index)?);
                    }

                    if face.len() >= 2 {
                        faces.push(face);
                    }
                }
                _ => {}
            }
        }

        return Ok(Self { vertices, faces });
    }

    fn bounds_transform(&self) -> (WorldPos, f32) {
        let mut min = self.vertices[0];
        let mut max = self.vertices[0];

        for vertex in &self.vertices {
            min.x = min.x.min(vertex.x);
            min.y = min.y.min(vertex.y);
            min.z = min.z.min(vertex.z);
            max.x = max.x.max(vertex.x);
            max.y = max.y.max(vertex.y);
            max.z = max.z.max(vertex.z);
        }

        let center = WorldPos::new(
            (min.x + max.x) / 2.0,
            (min.y + max.y) / 2.0,
            (min.z + max.z) / 2.0,
        );
        let max_extent = (max.x - min.x).max(max.y - min.y).max(max.z - min.z);
        let source_scale = if max_extent > 0.0 {
            1.0 / max_extent
        } else {
            1.0
        };

        return (center, source_scale);
    }
}

fn resolve_mesh_path(path: &Path) -> PathBuf {
    if path.exists() || path.is_absolute() {
        return path.to_path_buf();
    }

    return Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
}

fn parse_f32(
    value: Option<&str>,
    path: &Path,
    line_index: usize,
    name: &str,
) -> color_eyre::Result<f32> {
    let Some(value) = value else {
        return Err(color_eyre::eyre::eyre!(
            "{}:{}: missing vertex {name}",
            path.display(),
            line_index + 1
        ));
    };

    return value.parse::<f32>().map_err(|err| {
        color_eyre::eyre::eyre!(
            "{}:{}: invalid vertex {name}: {err}",
            path.display(),
            line_index + 1
        )
    });
}

fn parse_obj_index(
    value: &str,
    vertex_count: usize,
    path: &Path,
    line_index: usize,
) -> color_eyre::Result<usize> {
    let index = value
        .split('/')
        .next()
        .unwrap_or_default()
        .parse::<isize>()
        .map_err(|err| {
            color_eyre::eyre::eyre!(
                "{}:{}: invalid face index: {err}",
                path.display(),
                line_index + 1
            )
        })?;

    let resolved = if index < 0 {
        vertex_count as isize + index
    } else {
        index - 1
    };

    if resolved < 0 || resolved as usize >= vertex_count {
        return Err(color_eyre::eyre::eyre!(
            "{}:{}: face index {index} is out of bounds for {vertex_count} vertices",
            path.display(),
            line_index + 1
        ));
    }

    return Ok(resolved as usize);
}
