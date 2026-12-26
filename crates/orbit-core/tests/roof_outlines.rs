//! Outlines as they are drawn: walls a little out of line, a little out of square, with a vertex in the middle of a side.
//! 6.3 cuts such an outline by lines that nearly coincide, and every step of 6.5 then meets shapes a hair wide. Whatever
//! the outline, the roof must be there, once, at the right height, and no further out than its overhang.

#[path = "roof_util.rs"]
mod roof_util;
use roof_util::*;

use proptest::prelude::*;

use orbit_core::kinds::roof::layout::{assemble, height, RoofMember, RoofNote};
use orbit_core::kinds::roof::part::shell_at;
use orbit_core::kinds::roof::shapes::{OutlineEdge, RoofShape, RoofSpec};
use orbit_core::{Frame, InstId, V2, V3};

const PLATE: f64 = 3.0;

#[derive(Clone, Copy, Debug)]
struct Roof {
    shape: RoofShape,
    /// of a hip; a mansard has its two default pitches
    pitch: f64,
    overhang: f64,
}

/// Where the roof stands: turned by so many radians, moved, and perhaps in a mirrored group.
#[derive(Clone, Copy, Debug)]
struct Place {
    turn: f64,
    to: (f64, f64),
    mirror: bool,
}

const AT_HOME: Place = Place {
    turn: 0.0,
    to: (0.0, 0.0),
    mirror: false,
};

impl Place {
    fn frame(&self) -> Frame {
        let (sin, cos) = self.turn.sin_cos();
        let side = if self.mirror { -1.0 } else { 1.0 };
        Frame {
            origin: v(self.to.0, self.to.1).with_z(0.0),
            x: V3::new(cos, sin, 0.0),
            y: V3::new(-sin, cos, 0.0) * side,
            z: V3::Z,
        }
    }
}

/// How far a point is inside a convex counter-clockwise polygon, as the least distance to the line of a side.
fn depth(piece: &[V2], q: V2) -> f64 {
    pairs(piece)
        .map(|(a, b)| (*b - *a).cross(q - *a) / (*b - *a).length())
        .fold(f64::INFINITY, f64::min)
}

/// The unit vectors along the edge before each vertex and along the edge after it.
fn corners(outline: &[V2]) -> impl Iterator<Item = (V2, V2, V2)> + '_ {
    let n = outline.len();
    (0..n).map(move |i| {
        let (a, b, c) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
        (b, (b - a) / (b - a).length(), (c - b) / (c - b).length())
    })
}

/// How far out the overhang reaches: to where the eaves meet at the sharpest outward corner.
fn furthest(outline: &[V2], overhang: f64) -> f64 {
    corners(outline)
        .filter(|(_, before, after)| before.cross(*after) > 0.0)
        .map(|(_, before, after)| overhang / ((1.0 + before.dot(after)) / 2.0).sqrt())
        .fold(overhang, f64::max)
}

/// Assembles the roof and holds it against 6.1, 6.3 and 6.5, read off the outline. Lengths may differ by what the
/// tolerances of 5.2 allow: a few times `T_IN`.
fn check(outline: &[V2], roof: Roof, place: Place) -> Result<(), String> {
    let spec = RoofSpec {
        overhang: Some(roof.overhang),
        ..match roof.shape {
            RoofShape::Hip => spec(RoofShape::Hip, roof.pitch),
            other => RoofSpec::new(other),
        }
    };
    let edges: Vec<OutlineEdge> = outline
        .iter()
        .map(|q| OutlineEdge::new(None, *q, PLATE))
        .collect();
    let pieces: Vec<Vec<V2>> = build(&edges, &spec)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| p.part.footprint)
        .collect();
    let frame = place.frame();
    let to = |q: V2| frame.point(q.with_z(0.0)).xy();
    let member = RoofMember {
        frame,
        ..RoofMember::new(InstId(1), "r", edges, spec)
    };
    let made = assemble(&[member]).map_err(|e| e.to_string())?;
    let layout = &made.layout;
    let ask = |ok: bool, what: String| if ok { Ok(()) } else { Err(what) };

    // Walls a hair out of line are told of (roof_near_aligned.rs says when), and nothing else is.
    let known = |n: &RoofNote| n.code == orbit_core::diag::codes::W_NEAR_ALIGNED;
    ask(
        made.notes.iter().all(known),
        format!("notes: {:?}", made.notes),
    )?;
    ask(layout.outline.holes.is_empty(), "a hole".to_string())?;
    let placed: Vec<V2> = outline.iter().map(|q| to(*q)).collect();
    // Measured near the origin: far from it the area of a polygon drowns in rounding.
    let home = |p: &[V2]| p.iter().map(|q| *q - placed[0]).collect::<Vec<_>>();
    let (got, want) = (home(&layout.outline.pts), home(&placed));
    let off = (area(&got) - area(&want).abs()).abs();
    ask(
        off <= perimeter(&want) * 1.3e-4 && (perimeter(&got) - perimeter(&want)).abs() <= 1e-3,
        format!("the outline of the roof is {got:?}"),
    )?;

    // The faces are neither empty nor out in the garden.
    let polygons = || layout.faces.iter().flat_map(|f| &f.plan);
    let thin = polygons().find(|p| area(&home(p)) < 2.9e-5 * perimeter(p));
    ask(thin.is_none(), format!("a face without width: {thin:?}"))?;
    let reach = polygons()
        .flatten()
        .filter(|q| !in_polygon(&placed, **q))
        .map(|q| to_boundary(&placed, *q))
        .fold(0.0, f64::max);
    let most = furthest(outline, roof.overhang) * 1.05 + 1e-3;
    ask(reach <= most, format!("a face reaches {reach} m out"))?;

    // Over the plan, and around every vertex, where the lines crowd.
    let around = outline.iter().flat_map(|q| {
        (0..8).map(move |k| {
            let (sin, cos) = (k as f64 * std::f64::consts::FRAC_PI_4 + 0.1).sin_cos();
            *q + v(cos, sin) * 0.01
        })
    });
    let inside = samples(outline, 0.0, 14).into_iter().chain(around);
    for q in inside.filter(|q| in_polygon(outline, *q) && to_boundary(outline, *q) > 1e-3) {
        let at = to(q);
        let Some((under, top)) = shell_at(&layout.parts, at) else {
            return Err(format!("no roof over {q:?}"));
        };
        if roof.shape == RoofShape::Hip {
            let deepest = pieces.iter().map(|p| depth(p, q)).fold(f64::MIN, f64::max);
            let want = PLATE + roof.pitch * deepest;
            ask(
                (under - want).abs() <= 1e-4,
                format!("the underside at {q:?} is {under}, not {want}"),
            )?;
        }
        let over: Vec<f64> = layout
            .faces
            .iter()
            .filter(|f| {
                let clear = |p: &Vec<V2>| in_polygon(p, at) && to_boundary(p, at) > 1e-4;
                f.plan.iter().any(clear)
            })
            .map(|f| height(f, at))
            .collect();
        ask(
            over.len() <= 1 && over.iter().all(|z| (z - top).abs() <= 1e-4),
            format!("faces at {over:?} over {q:?}, and a top at {top}"),
        )?;
        let near = |p: &Vec<V2>| in_polygon(p, at) || to_boundary(p, at) < 2e-4;
        ask(polygons().any(near), format!("no face over {q:?}"))?;
    }

    // The overhang is there along every wall and round every outward corner.
    let along = pairs(outline).flat_map(|(a, b)| {
        let d = (*b - *a) / (*b - *a).length();
        let len = (*b - *a).length();
        (0..36).map(move |k| {
            let (step, out) = ((k / 3) as f64, [0.02, 0.5, 0.98][k % 3]);
            *a + d * (len * (step + 0.5) / 12.0) - d.perp() * (roof.overhang * out)
        })
    });
    let round = corners(outline)
        .filter(|(_, before, after)| before.cross(*after) > 0.0)
        .map(|(q, before, after)| {
            let out = -(before.perp() + after.perp());
            q + out * (0.98 * roof.overhang / out.length())
        });
    let bare = along
        .chain(round)
        .find(|q| shell_at(&layout.parts, to(*q)).is_none());
    ask(bare.is_none(), format!("no overhang at {bare:?}"))
}

struct Case {
    what: &'static str,
    /// what came of it before
    gave: &'static str,
    outline: &'static [(f64, f64)],
    roof: Roof,
    place: Place,
}

/// Found by the property test below, each the first of its kind.
const CASES: &[Case] = &[
    Case {
        what: "two edges of one line that is drawn through neither of their corners",
        gave: "E-ROOF-COMPLEX",
        outline: &[
            (0.0, 3.0),
            (1.000003882292506, 3.0000050013820463),
            (1.0, 1.0),
            (3.0, 1.0),
            (6.0, 1.0),
            (6.0, 0.0),
            (9.0, 0.0),
            (9.000005228175995, 5.000002396227545),
            (6.0, 5.0),
            (3.0, 5.0),
            (1.0, 5.0),
            (1.0000025376048745, 8.000005285737284),
            (0.0, 8.0),
        ],
        roof: Roof {
            shape: RoofShape::Mansard,
            pitch: 0.4919151159092089,
            overhang: 1.0,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "free edges that part 1.5 mm from where they were drawn to meet",
        gave: "E-INTERNAL",
        outline: &[
            (-1.30860190721048e-5, 0.9999769240246236),
            (2.999936158800353, 0.9999729188211407),
            (3.0000207326891064, -2.120522844610242e-5),
            (4.000007987733985, 3.731852936152343e-5),
            (3.9999443140592494, 1.0000275231710143),
            (7.000000300958633, 0.9999905658450634),
            (6.999962513519448, 1.9999370599340058),
            (7.999991001451336, 2.000007526778918),
            (7.999952886161198, 2.499953138339664),
            (7.999956684265428, 3.00002932922476),
            (11.000006290923796, 3.000001936921222),
            (10.999963320446339, 6.000005100603419),
            (8.000026248828142, 6.000011465735307),
            (7.99997266013385, 4.9999987563446675),
            (7.000036663421116, 4.999966998266543),
            (7.000017038432487, 7.000033316887683),
            (3.9999918607342657, 6.999975094614739),
            (4.000004948180642, 7.999993243505697),
            (2.999952598245797, 8.000052945076435),
            (1.751749684372487e-5, 8.000044799471887),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.3931732221645696,
            overhang: 0.05,
        },
        place: Place {
            turn: 4.932245459670612,
            to: (-6338.201385740884, -214.49606593377666),
            mirror: false,
        },
    },
    Case {
        what: "a slight bend whose stretches overlap twice",
        gave: "E-INTERNAL",
        outline: &[
            (0.0, 2.0),
            (3.0, 2.0),
            (3.0, 1.0),
            (6.0002123621617, 1.000133380017889),
            (7.0, 1.0),
            (7.0, 2.0),
            (9.0, 2.0),
            (8.999961707599525, 6.999599142103026),
            (6.999961844842286, 7.000056536521137),
            (6.0, 7.0),
            (3.0000482106581465, 6.999831841435629),
            (0.0, 7.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.4079395182806002,
            overhang: 1.0,
        },
        place: Place {
            turn: 1.3032626100135694,
            to: (-168.76216914895576, 7116.414727142626),
            mirror: false,
        },
    },
    Case {
        what: "a piece whose side is a chain of nearly straight edges",
        gave: "E-INTERNAL",
        outline: &[
            (0.0003933032646667866, 1.9997922751564001),
            (0.9996454441507654, 2.0003585679362788),
            (1.0003309151940676, 0.999724782500731),
            (2.9999874879865964, 0.9997459478318973),
            (2.9998313609900435, 6.000037829536525),
            (0.9996728687181762, 6.000217937237948),
            (0.9996664415864437, 5.00035173897765),
            (0.5000587818128696, 5.000094445950014),
            (4.635277749915495e-5, 4.999779098741695),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.0985394295820496,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: true,
        },
    },
    Case {
        what: "a midpoint 3 µm off the line of its side",
        gave: "E-INTERNAL",
        outline: &[
            (0.0, 2.0),
            (1.0, 2.0),
            (4.0, 2.0),
            (6.999998314321696, 2.00000194330984),
            (7.0, 3.0),
            (9.999997831839991, 3.0000019001242957),
            (11.999999698703975, 3.0000006149397027),
            (12.0, 6.0),
            (10.000002448744922, 5.999997418883931),
            (10.0, 5.0),
            (6.99999824866273, 5.000000848079311),
            (7.0, 8.0),
            (3.999999786408146, 8.000000167685737),
            (1.0, 8.0),
            (1.0, 5.0),
            (0.5, 5.0),
            (0.0, 5.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.0650956982681072,
            overhang: 0.3,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "a midpoint under a micrometre off the line of its side",
        gave: "E-INTERNAL",
        outline: &[
            (0.0, 1.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (3.0, 2.0),
            (3.0000007794653505, 1.5000004218739713),
            (3.0, 1.0),
            (4.0, 1.0),
            (4.000000136579931, -7.002591715343934e-7),
            (6.0, 0.0),
            (5.9999996027497415, 7.000000565964889),
            (3.999999979245547, 6.999999704428315),
            (4.000000600711642, 8.000000214849742),
            (3.0, 8.0),
            (2.999999419374334, 6.000000341277821),
            (1.0, 6.0),
            (1.0, 5.0),
            (0.0, 5.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.0912438455049083,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "an edge that runs within T_IN of a side it is not on",
        gave: "half a metre of eave without its overhang",
        outline: &[
            (0.0, 1.0),
            (0.5, 1.0),
            (1.0, 1.0),
            (2.9999644860084698, 1.0000079166395135),
            (3.0, 8.0),
            (1.0, 8.0),
            (1.0, 5.0),
            (0.0, 5.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.3630080317250903,
            overhang: 0.3,
        },
        place: Place {
            turn: 4.966546286187665,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "a piece narrower than T_IN",
        gave: "no roof at a point inside",
        outline: &[
            (4.267365413714138e-6, 0.9999974097746904),
            (2.0, 1.0),
            (2.0, 3.0),
            (5.0, 3.0),
            (5.0, 5.0),
            (3.5, 5.0),
            (2.0, 5.0),
            (7.050101626511568e-7, 5.000003799363519),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.4976318668980166,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.4278610452550912,
            to: (0.0, 0.0),
            mirror: true,
        },
    },
    Case {
        what: "two sides of a piece joined by a very short edge",
        gave: "an underside 5 mm too high",
        outline: &[
            (-0.0006041487133781947, 1.0033607011441352),
            (1.003485227012701, 0.9968336346107499),
            (1.004305341422543, -0.004297035559575753),
            (2.0025613938999736, 0.0019191922562969074),
            (1.9987914477169426, 0.9985945181984177),
            (5.0003348579281575, 1.0038992468147456),
            (5.00028406872532, 1.9987514285903292),
            (5.999277475137162, 2.004552498040424),
            (5.998096169707635, 8.002158343630864),
            (5.000882855774483, 8.001434232534837),
            (1.9995841529056233, 7.998235871198468),
            (1.9979067520853204, 6.503226119050537),
            (1.9964253962037726, 5.003370977485895),
            (0.9998448304737481, 5.000283084479874),
            (0.9976795191186308, 7.998525215330295),
            (0.00425679785236556, 8.001769813709027),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.0242219266171069,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "three boundaries through one point of a mansard",
        gave: "E-ROOF-CLIFF over a length of nothing",
        outline: &[
            (11.452137376391955, 6.109483489692472),
            (3.4250492781478767, 5.071828456523461),
            (-0.5559134054949707, 9.329393284355875),
            (-2.196493716143638, 7.421491867330175),
            (-9.529646798688367, 4.774416174984872),
            (-14.005102702277654, -0.1205448850457354),
            (-7.203408879027454, -2.6035898976444907),
            (-3.6430575056611194, -5.291368808363353),
            (1.6734247113596494, -13.852829826757945),
            (3.6813629585086693, -6.385282584005093),
            (5.0158974886599985, -0.5493625682463226),
        ],
        roof: Roof {
            shape: RoofShape::Mansard,
            pitch: 1.3343020950071396,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.0,
            to: (3571.8247031099727, 6903.306472787266),
            mirror: false,
        },
    },
    Case {
        what: "three boundaries through one point, mirrored",
        gave: "E-ROOF-CLIFF over a length of nothing",
        outline: &[
            (7.91706899638231, 2.6155454732545236),
            (5.608792733964123, 9.800704824735584),
            (1.9549666461829998, 8.822746555441789),
            (-3.756634958806654, 6.986881960219528),
            (-4.733556197803724, 1.7225085742946011),
            (-8.384027543748877, 0.6659293605419281),
            (-8.432853052527332, -3.4237154360747617),
            (-3.5787984839445954, -9.642951154890799),
            (0.4172396271034932, -8.721535144175814),
            (4.0416891877759165, -3.7901187938658745),
            (13.32344442909057, -4.95497862412922),
        ],
        roof: Roof {
            shape: RoofShape::Mansard,
            pitch: 0.9573064380637712,
            overhang: 0.3,
        },
        place: Place {
            turn: 0.0,
            to: (-3209.4740115794757, -6753.410908860755),
            mirror: true,
        },
    },
    Case {
        what: "three planes of one wall a hair apart",
        gave: "a point without a face",
        outline: &[
            (0.0, 2.0),
            (1.0, 2.0),
            (1.0, 1.5),
            (1.0000001184135252, 0.9999999891034789),
            (3.0, 1.0),
            (3.99999968230879, 0.9999995341808751),
            (5.00000014977261, 0.9999999695825584),
            (7.0, 1.0),
            (7.0, 6.0),
            (5.0, 6.0),
            (4.999999490550903, 7.999999886045673),
            (3.9999995111035, 7.999999919797748),
            (4.0, 7.0),
            (3.0, 7.0),
            (3.0, 8.0),
            (0.9999995071525785, 7.999999440222636),
            (-6.390755472041696e-7, 7.99999979960749),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.3077608633481114,
            overhang: 0.05,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: true,
        },
    },
    Case {
        what: "a piece 12 mm wide and 6 m long",
        gave: "a face that reached 309 m out",
        outline: &[
            (0.00209024665019901, 0.0016840751651530524),
            (2.0, 0.0),
            (2.001942912249775, 1.0008892059740415),
            (3.9981593118646828, 0.9990398605198223),
            (4.0, 2.0),
            (6.002611828059991, 1.9993359528959291),
            (6.0, 7.0),
            (4.000295193981459, 6.997835108964189),
            (4.00246532121736, 6.00169554046109),
            (2.0, 6.0),
            (2.0, 5.0),
            (0.0, 5.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 1.2360039784885941,
            overhang: 0.3,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "a piece a tenth of a millimetre wide",
        gave: "a face that reached 17 km out",
        outline: &[
            (3.128441747886223e-5, 1.000026739430719),
            (1.9999721923607636, 1.0000247614679965),
            (2.0000533926157966, 3.000043200968512),
            (4.999986826732542, 3.000035930000779),
            (8.000018754143975, 3.000000539886232),
            (8.000002701423998, 0.9999872091017638),
            (9.000041217181547, 0.9999756428229577),
            (11.999947349322188, 1.0000039004383434),
            (12.000045533983362, 5.999991698771406),
            (8.999980687644474, 5.999984488328733),
            (8.999975240007558, 6.999955713640158),
            (8.000013731596917, 7.000056159269427),
            (7.999971670957887, 6.000009128478267),
            (4.999976693443862, 5.999950624738801),
            (4.999966806400947, 7.999967719910917),
            (2.000045014990208, 8.000046308891191),
            (2.000034244956998, 5.999969440908121),
            (4.522481850319534e-6, 6.000023202633837),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.2716009931121901,
            overhang: 0.3,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "a piece 3 µm wide between two larger ones",
        gave: "two faces over one point",
        outline: &[
            (1.0676074481802711e-6, 1.0000013038495736),
            (1.0000004596231329, 0.999997892012876),
            (1.000000423762933, 2.000000301703159),
            (1.9999978909365317, 2.000002439470078),
            (1.9999993417002375, 0.9999993163413634),
            (4.0000004232743365, 1.0000008682212038),
            (4.00000093451161, 4.820024585369084e-7),
            (6.999998684846567, 2.576505555413211e-6),
            (6.999998654639973, 1.999998282136732),
            (10.00000217811458, 2.000001533026469),
            (10.000001036845086, 6.000002803291486),
            (6.99999742942333, 6.000002717382681),
            (7.000000959215386, 5.000002224873632),
            (4.000001307509183, 5.000000631558754),
            (4.000000004972349, 6.999998767204148),
            (1.9999976839600278, 6.999998078650267),
            (1.9999974769055824, 4.999997487510404),
            (0.9999971460117408, 5.000001900779283),
            (1.0000020042863078, 7.000000709462801),
            (1.0481937576014295e-6, 6.99999773313252),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.4686136795565179,
            overhang: 1.0,
        },
        place: Place {
            turn: 0.0,
            to: (0.0, 0.0),
            mirror: false,
        },
    },
    Case {
        what: "two lines a millionth apart that cross beyond a third",
        gave: "E-INTERNAL",
        outline: &[
            (0.0, 0.0),
            (0.9999978871192937, 0.0),
            (0.9999979152508764, 1.0),
            (2.0, 1.0),
            (2.0, 2.0),
            (3.0, 2.0),
            (3.0, 6.0),
            (2.0, 6.0),
            (2.0, 5.0),
            (1.0, 5.0),
            (0.9999980885285946, 7.0),
            (0.0, 7.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.2,
            overhang: 0.3,
        },
        place: AT_HOME,
    },
    Case {
        what: "an edge T_ON off the side of a piece that lies T_IN off a larger one",
        gave: "a wall without its overhang",
        outline: &[
            (0.0, 2.0),
            (2.0, 2.000001550222485),
            (5.0, 2.0),
            (5.0, 0.0),
            (7.0, 0.0),
            (7.0, 2.0000040431378117),
            (8.0, 2.0),
            (8.0, 5.0),
            (7.0, 5.0),
            (5.0, 5.0),
            (2.0, 5.0),
            (0.0, 5.0),
        ],
        roof: Roof {
            shape: RoofShape::Hip,
            pitch: 0.2,
            overhang: 0.3,
        },
        place: AT_HOME,
    },
];

#[test]
fn roof_6_3_outlines_that_once_failed() {
    let failed: Vec<String> = CASES
        .iter()
        .filter_map(|c| {
            let outline: Vec<V2> = c.outline.iter().map(|p| v(p.0, p.1)).collect();
            let e = check(&outline, c.roof, c.place).err()?;
            Some(format!("{} (it gave: {}): {e}", c.what, c.gave))
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The bend of the review, an L with one vertex moved, from under every tolerance to a visible one.
#[test]
fn roof_6_3_a_wall_bent_by_any_amount_has_a_roof() {
    let roof = Roof {
        shape: RoofShape::Hip,
        pitch: 0.75,
        overhang: 0.3,
    };
    for step in 0..60 {
        let by = 10f64.powf(-8.0 + step as f64 * 0.125);
        for (dx, dy) in [(by, 0.0), (0.0, by), (-by, 0.0), (0.0, -by), (by, -by)] {
            for i in 0..L.len() {
                let mut outline: Vec<V2> = L.iter().map(|p| v(p.0, p.1)).collect();
                // A vertex of the L, and one put in the middle of the side after it.
                let middle = (outline[i] + outline[(i + 1) % L.len()]) * 0.5;
                outline.insert(i + 1, middle + v(dx, dy));
                if let Err(e) = check(&outline, roof, AT_HOME) {
                    panic!("middle of side {i} moved by ({dx:e}, {dy:e}): {e}");
                }
                outline.remove(i + 1);
                outline[i] = outline[i] + v(dx, dy);
                if let Err(e) = check(&outline, roof, AT_HOME) {
                    panic!("vertex {i} moved by ({dx:e}, {dy:e}): {e}");
                }
            }
        }
    }
}

/// Up to five columns side by side, each from its own bottom to its own top. Neighbours of one height leave a vertex in
/// the middle of a straight side.
fn columns() -> impl Strategy<Value = Vec<V2>> {
    prop::collection::vec((1u8..4, 0u8..4, 5u8..9), 2..6).prop_map(|cols| {
        let (mut below, mut above, mut x) = (Vec::new(), Vec::new(), 0.0);
        for (width, lo, hi) in cols {
            let next = x + width as f64;
            for (chain, y) in [(&mut below, lo as f64), (&mut above, hi as f64)] {
                if chain.last() != Some(&v(x, y)) {
                    chain.push(v(x, y));
                }
                chain.push(v(next, y));
            }
            x = next;
        }
        below.extend(above.into_iter().rev());
        below
    })
}

fn star() -> impl Strategy<Value = Vec<V2>> {
    prop::collection::vec((5.0f64..15.0, 0.1f64..0.9), 5..12).prop_map(|p| {
        let n = p.len() as f64;
        let ray = |(i, (r, jitter)): (usize, &(f64, f64))| {
            let (sin, cos) = ((i as f64 + jitter) / n * std::f64::consts::TAU).sin_cos();
            v(r * cos, r * sin)
        };
        p.iter().enumerate().map(ray).collect()
    })
}

/// An outline with some or all of its vertices moved by up to a tenth of a micrometre, or up to 0.2 m, or anything between.
fn drawn_by_hand() -> impl Strategy<Value = Vec<V2>> {
    let moved = prop::collection::vec((-1.0f64..1.0, -1.0f64..1.0, 0.0f64..1.0), 32);
    (
        prop_oneof![2 => columns(), 1 => star()],
        -7.5f64..-0.7,
        moved,
        prop_oneof![Just(0.25), Just(1.0)],
    )
        .prop_map(|(mut outline, size, moved, share)| {
            for (q, (dx, dy, _)) in outline.iter_mut().zip(moved).filter(|(_, m)| m.2 < share) {
                *q = *q + v(dx, dy) * 10f64.powf(size);
            }
            outline
        })
}

fn roof() -> impl Strategy<Value = Roof> {
    let shape = prop_oneof![4 => Just(RoofShape::Hip), 1 => Just(RoofShape::Mansard)];
    (
        shape,
        0.2f64..1.5,
        prop_oneof![Just(0.3), Just(0.05), Just(1.0)],
    )
        .prop_map(|(shape, pitch, overhang)| Roof {
            shape,
            pitch,
            overhang,
        })
}

fn place() -> impl Strategy<Value = Place> {
    let turn = prop_oneof![2 => Just(0.0), 1 => 0.0f64..std::f64::consts::TAU];
    let to = prop_oneof![2 => Just((0.0, 0.0)), 1 => (-8000.0f64..8000.0, -8000.0f64..8000.0)];
    (turn, to, prop::bool::weighted(0.2)).prop_map(|(turn, to, mirror)| Place { turn, to, mirror })
}

proptest! {
    // PROPTEST_CASES asks for more: none failed in half a million.
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn roof_6_5_random_outlines_drawn_by_hand(outline in drawn_by_hand(), roof in roof(), place in place()) {
        let inside = corners(&outline).filter(|(_, d, e)| d.cross(*e) < 0.0).count();
        prop_assume!(inside <= orbit_core::kinds::roof::pieces::MAX_REFLEX);
        if let Err(e) = check(&outline, roof, place) {
            return Err(TestCaseError::fail(e));
        }
    }
}
