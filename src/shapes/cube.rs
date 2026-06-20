use crate::geometry::EdgePool;
use crate::points::PointPool;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Cube {
    center: WorldPos,
    vertices: [usize; 8],
}

impl Cube {
    /*
     * bit 0 = x side, bit 1 = y side, bit 2 = z side
     *
     * z front:        z back:
     * 010  011        110  111
     * 000  001        100  101
     */
    pub fn new(
        pos: WorldPos,
        length: f32,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
    ) -> Self {
        let base = point_pool.world_x.len();
        let vertices = [
            WorldPos::new(pos.x, pos.y, pos.z),                   // 000 = 0
            WorldPos::new(pos.x + length, pos.y, pos.z),          // 001 = 1
            WorldPos::new(pos.x, pos.y - length, pos.z),          // 010 = 2
            WorldPos::new(pos.x + length, pos.y - length, pos.z), // 011 = 3
            WorldPos::new(pos.x, pos.y, pos.z + length),          // 100 = 4
            WorldPos::new(pos.x + length, pos.y, pos.z + length), // 101 = 5
            WorldPos::new(pos.x, pos.y - length, pos.z + length), // 110 = 6
            WorldPos::new(pos.x + length, pos.y - length, pos.z + length), // 111 = 7
        ];
        point_pool.add_points(vertices);
        let cube = Self {
            center: WorldPos::new(
                pos.x + length / 2.0,
                pos.y - length / 2.0,
                pos.z + length / 2.0,
            ),
            vertices: std::array::from_fn(|i| i + base),
        };

        for i in 0..8 {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    edge_pool.add_edge(cube.vertices[i], cube.vertices[i | bit]);
                }
            }
        }

        return cube;
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}
