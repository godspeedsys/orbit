//! Scenes built by hand, for the tests and for `orbit demo-scene`, until the engine makes them (11.1).

use orbit_core::ids::{InstId, MaterialId};
use orbit_core::num::V3;
use orbit_core::scene::{ItemMesh, Material, MeshError, NamedView, Scene};

fn material(id: u128, name: &str, rgb: u32, alpha: f32) -> Material {
    let channel = |shift: u32| (rgb >> shift & 0xff) as f32 / 255.0;
    let color = [channel(16), channel(8), channel(0), alpha];
    Material::new(MaterialId(id), name, color)
}

/// The surface of the filled boxes of a grid. Faces between two filled boxes cancel, so a wall with a window is one
/// closed surface, like the skin of a body (5.4).
fn push_grid(
    item: &mut ItemMesh,
    [xs, ys, zs]: [&[f64]; 3],
    filled: impl Fn(usize, usize, usize) -> bool,
    material: &Material,
) -> Result<(), MeshError> {
    let (nx, ny, nz) = (xs.len(), ys.len(), zs.len());
    let within = |i: usize, n: usize| i < n.saturating_sub(1);
    let mut verts = Vec::new();
    for z in zs {
        for y in ys {
            verts.extend(xs.iter().map(|x| V3::new(*x, *y, *z)));
        }
    }
    let at = |i: usize, j: usize, k: usize| i + nx * (j + ny * k);
    // Outside the grid is empty: index 0 wraps to usize::MAX.
    let full = |i: usize, j: usize, k: usize| {
        within(i, nx) && within(j, ny) && within(k, nz) && filled(i, j, k)
    };
    let mut rings: Vec<[usize; 4]> = Vec::new();
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                if !full(i, j, k) {
                    continue;
                }
                let v = |a: usize, b: usize, c: usize| at(i + a, j + b, k + c);
                let faces = [
                    (
                        full(i.wrapping_sub(1), j, k),
                        [v(0, 0, 0), v(0, 0, 1), v(0, 1, 1), v(0, 1, 0)],
                    ),
                    (
                        full(i + 1, j, k),
                        [v(1, 0, 0), v(1, 1, 0), v(1, 1, 1), v(1, 0, 1)],
                    ),
                    (
                        full(i, j.wrapping_sub(1), k),
                        [v(0, 0, 0), v(1, 0, 0), v(1, 0, 1), v(0, 0, 1)],
                    ),
                    (
                        full(i, j + 1, k),
                        [v(0, 1, 0), v(0, 1, 1), v(1, 1, 1), v(1, 1, 0)],
                    ),
                    (
                        full(i, j, k.wrapping_sub(1)),
                        [v(0, 0, 0), v(0, 1, 0), v(1, 1, 0), v(1, 0, 0)],
                    ),
                    (
                        full(i, j, k + 1),
                        [v(0, 0, 1), v(1, 0, 1), v(1, 1, 1), v(0, 1, 1)],
                    ),
                ];
                rings.extend(
                    faces
                        .iter()
                        .filter(|(covered, _)| !covered)
                        .map(|(_, r)| *r),
                );
            }
        }
    }
    let rings: Vec<&[usize]> = rings.iter().map(|r| &r[..]).collect();
    item.push_solid(&verts, &rings, material)
}

fn push_box(item: &mut ItemMesh, a: [f64; 3], b: [f64; 3], m: &Material) -> Result<(), MeshError> {
    let [x, y, z] = [0, 1, 2].map(|i| [a[i], b[i]]);
    push_grid(item, [&x, &y, &z], |_, _, _| true, m)
}

/// The numbers of the scene that the tests ask about.
pub const HOUSE_ITEMS: [&str; 9] = [
    "ground",
    "slab",
    "shell",
    "gables",
    "attic",
    "south_window.frame",
    "south_window.glass",
    "front",
    "stack",
];
pub const HOUSE_MATERIALS: usize = 7;

/// A house much like Model A (9.6): 8 m by 6 m, walls 2.7 m high and 200 mm thick with a door and a window in the south
/// wall, a gable roof of 9:12 with its ridge along x, a glass pane in the window and a chimney. South is -y.
pub fn house() -> Result<Scene, MeshError> {
    let grass = material(1, "grass", 0x7C9A5B, 1.0);
    let concrete = material(2, "concrete", 0xB8B8B4, 1.0);
    let stucco = material(3, "stucco", 0xE6E0D2, 1.0);
    let shingle = material(4, "shingle", 0x6B5A4A, 1.0);
    let timber = material(5, "timber", 0xB58B5A, 1.0);
    let glass = material(6, "glass", 0xA9C8D8, 0.35);
    let brick = material(7, "brick", 0xA65A44, 1.0);

    let mut items = Vec::new();
    let mut add = |kind: &str, class: &str| {
        let n = items.len();
        let name = HOUSE_ITEMS.get(n).copied().unwrap_or("extra");
        items.push(ItemMesh::new(InstId(n as u128 + 1), name, kind, class));
        n
    };
    let [ground, slab, shell, gables, attic, frame, pane, front, stack] = [
        ("terrain", "site"),
        ("floor", "floor"),
        ("wall", "wall"),
        ("wall", "wall"),
        ("roof", "roof"),
        ("window", "window"),
        ("window", "window"),
        ("door", "door"),
        ("chimney", "object"),
    ]
    .map(|(kind, class)| add(kind, class));

    push_box(
        &mut items[ground],
        [-3.0, -4.0, -0.3],
        [11.0, 10.0, 0.0],
        &grass,
    )?;
    push_box(
        &mut items[slab],
        [0.2, 0.2, 0.0],
        [7.8, 5.8, 0.15],
        &concrete,
    )?;

    // The door is at 1.5 to 2.4 along the south wall, the window at 4.6 to 6.4 and 0.9 to 2.1 up.
    let xs = [0.0, 0.2, 1.5, 2.4, 4.6, 6.4, 7.8, 8.0];
    let ys = [0.0, 0.2, 5.8, 6.0];
    let zs = [0.0, 0.15, 0.9, 2.1, 2.7];
    let wall = |i: usize, j: usize, k: usize| {
        let door = i == 2 && j == 0 && k < 3;
        let window = i == 4 && j == 0 && k == 2;
        (i == 0 || i == 6 || j != 1) && !door && !window
    };
    push_grid(&mut items[shell], [&xs, &ys, &zs], wall, &stucco)?;

    // The gable walls: triangles between the wall tops and the roof.
    for x in [0.0, 7.8] {
        let section = [(0.0, 2.7), (6.0, 2.7), (3.0, 4.95)];
        let side = |x: f64| section.map(|(y, z)| V3::new(x, y, z));
        let verts = [side(x), side(x + 0.2)].concat();
        let rings: [&[usize]; 5] = [
            &[0, 2, 1],
            &[3, 4, 5],
            &[0, 1, 4, 3],
            &[1, 2, 5, 4],
            &[2, 0, 3, 5],
        ];
        items[gables].push_solid(&verts, &rings, &stucco)?;
    }

    // The roof: a chevron along x, 250 mm thick, its underside through the outer top edges of the walls.
    let (pitch, overhang, rise) = (0.75, 0.45, 0.25 * 1.25);
    let eave = 2.7 - overhang * pitch;
    let section = [
        (-overhang, eave),
        (3.0, 4.95),
        (6.0 + overhang, eave),
        (6.0 + overhang, eave + rise),
        (3.0, 4.95 + rise),
        (-overhang, eave + rise),
    ];
    let side = |x: f64| section.map(|(y, z)| V3::new(x, y, z));
    let verts = [side(-overhang), side(8.0 + overhang)].concat();
    let rings: [&[usize]; 10] = [
        &[0, 5, 4, 1],
        &[1, 4, 3, 2],
        &[6, 7, 10, 11],
        &[7, 8, 9, 10],
        &[0, 1, 7, 6],
        &[1, 2, 8, 7],
        &[2, 3, 9, 8],
        &[3, 4, 10, 9],
        &[4, 5, 11, 10],
        &[5, 0, 6, 11],
    ];
    items[attic].push_solid(&verts, &rings, &shingle)?;

    let around = |i: usize, _: usize, k: usize| i != 1 || k != 1;
    let grid: [&[f64]; 3] = [
        &[4.6, 4.66, 6.34, 6.4],
        &[0.06, 0.14],
        &[0.9, 0.96, 2.04, 2.1],
    ];
    push_grid(&mut items[frame], grid, around, &timber)?;
    push_box(
        &mut items[pane],
        [4.66, 0.09, 0.96],
        [6.34, 0.11, 2.04],
        &glass,
    )?;
    push_box(
        &mut items[front],
        [1.5, 0.08, 0.0],
        [2.4, 0.12, 2.1],
        &timber,
    )?;
    push_box(&mut items[stack], [6.3, 3.6, 0.15], [6.9, 4.2, 6.0], &brick)?;

    let views = vec![NamedView {
        name: "porch".into(),
        eye: V3::new(2.0, -7.0, 1.6),
        target: V3::new(4.0, 0.0, 1.6),
        ortho_height: None,
    }];
    let materials = vec![grass, concrete, stucco, shingle, timber, glass, brick];
    Ok(Scene::assemble(materials, items, views))
}
