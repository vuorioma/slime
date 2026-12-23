use super::*;

#[test]
fn defaults_keep_their_types_and_can_be_overridden() {
    let p = encode(
        r#"
        (defn block [(size [2 4 6]) (label "a; b [c], \"d\"")] (box size))
        (defn myshape [(name "Brass ring") (r 2)]
            (union (block) (block :label name :size [6 4 2]) (sphere r)))"#,
    )
    .unwrap();
    assert_eq!(p.params.len(), 1);
    assert_eq!(p.params[0].name, "r");
    assert_eq!(p.ops[0][1], 1f32.to_bits());
    assert_eq!(p.ops[1][1], 3f32.to_bits());
    assert_eq!(p.ops[3], [SPHERE, 2f32.to_bits(), 0, 0]);
    let err = encode(r#"(defn myshape [(label "a ; b")] (sphere label))"#).unwrap_err();
    assert!(err.contains("a ; b"));
    assert!(encode(r#"(defn myshape [(label "unfinished)] (box))"#).is_err());
}

#[test]
fn defaults_have_no_parameter_bounds() {
    assert!(encode("(defn myshape [(r 1 0 2)] (sphere r))").is_err());
    let mut p = encode("(defn myshape [(x 1)] (translate [x 0 0] (box)))").unwrap();
    p.params[0].value = 200.;
    p.refresh().unwrap();
    assert_eq!(p.ops[0], [TRANSLATE, 200f32.to_bits(), 0, 0]);
}

#[test]
fn chosen_values_replace_defaults_by_name() {
    let source = "(defn myshape [(r 2) (lift 1)] (translate [0 lift 0] (sphere r)))";
    let chosen = [Parameter {
        name: "lift".into(),
        value: 3.,
        default: 0.,
    }];
    let p = encode_with(source, &chosen).unwrap();
    assert_eq!(p.ops[0], [TRANSLATE, 0, 3f32.to_bits(), 0]);
    assert_eq!(p.ops[1], [SPHERE, 2f32.to_bits(), 0, 0]);
    // The default stays the file's, so a reset goes back to it.
    assert_eq!((p.params[1].value, p.params[1].default), (3., 1.));
}

#[test]
fn dump_shows_raw_words_parameters_and_inline_vertices() {
    let listing = body("(rotate [0 a 0] (extrude (* 2 a) (polygon [[0 0] [1 0] [0 1]])))")
        .unwrap()
        .to_string();
    assert!(listing.contains("0000  00000001 00000000 3f800000 00000000  ROTATE 0 1 0"));
    assert!(listing.contains("a = 1 (default 1)"));
    assert!(listing.contains("SLAB 2"));
    assert!(listing.contains("POLYGON 3 vertices"));
    assert_eq!(listing.matches("VERTEX").count(), 3);
    assert!(listing.trim_end().ends_with("EXTRUDE"));
}

#[test]
fn wide_union_folds_pairwise() {
    let p =
        body("(union (translate [-3 0 0] (sphere 1)) (sphere 2) (translate [3 0 0] (sphere 1)))")
            .unwrap();
    assert_eq!(p.ops.iter().filter(|op| op[0] == UNION).count(), 2);
}

fn body(expr: &str) -> Result<Program> {
    encode(&format!("(defn myshape [a] {expr})"))
}

#[test]
fn construction_folds_values_and_expands_for() {
    let p = encode(
        "(def width (+ 0.25 0.25))
        (defn bead [x (r width)] (translate :offset [x 0 0] (sphere :r r)))
        (defn myshape [] (let [step (* 2 width)]
            (union (for [i (range 3 -1 -1) j [-1 1]] (bead :r width :x (* j step i))))))",
    )
    .unwrap();
    let xs: Vec<_> = p
        .ops
        .iter()
        .filter(|op| op[0] == TRANSLATE)
        .map(|op| f32::from_bits(op[1]))
        .collect();
    assert_eq!(xs, [-3., 3., -2., 2., -1., 1., 0., 0.]);
    assert_eq!(p.distances, 2);
}

#[test]
fn vector_math_and_named_calls() {
    let p = body(
        "(let [n (normalize (cross [2 0 0] [0 3 0]))
                d (dot [1 2] [2 1])]
              (translate (+ [1 2 3] (* n d)) (box :size (/ [4 8 12] 2))))",
    )
    .unwrap();
    assert_eq!(
        p.ops[0],
        [TRANSLATE, 1f32.to_bits(), 2f32.to_bits(), 7f32.to_bits()]
    );
    assert_eq!(
        p.ops[1],
        [BOX, 1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits()]
    );
}

#[test]
fn parameter_values_are_written_into_the_records() {
    let mut p = encode(
        "(defn myshape [angle (width 2) (factor 0.5) (count 2)]
       (rotate [0 (* 2 angle) 0] (union (for [i (range count)] (box [(* width factor) 1 1])))))",
    )
    .unwrap();
    assert_eq!(p.ops[0], [ROTATE, 0, 2f32.to_bits(), 0]);
    assert_eq!(
        p.ops[1],
        [BOX, 0.5f32.to_bits(), 0.5f32.to_bits(), 0.5f32.to_bits()]
    );
    assert_eq!(p.ops.len(), 4);
    p.params[0].value = 2.;
    p.params[1].value = 4.;
    // A parameter can also decide how many shapes there are.
    p.params[3].value = 3.;
    p.refresh().unwrap();
    assert_eq!(p.ops[0], [ROTATE, 0, 4f32.to_bits(), 0]);
    assert_eq!(p.ops[1][1], 1f32.to_bits());
    assert_eq!(p.ops.len(), 6);
    assert_eq!(p.params[1].default, 2.);

    // A value that cannot be encoded leaves the program as it was.
    p.params[1].value = -1.;
    assert!(p.refresh().is_err());
    assert_eq!(p.ops.len(), 6);
}

#[test]
fn errors_are_caught_before_upload() {
    for expr in [
        "(extrude 1 (box))",
        "(revolve (sphere))",
        "(union (circle) (box))",
        "(scale 0 (box))",
        "(scale [1 2 3] (box))",
        "(shell -1 (box))",
        "(box [2 1])",
        "(sphere :r 1 :r 2)",
        "(difference (box))",
        "(circle)",
        "(extrude 1 (polygon [[0 0] [1 0]]))",
        "(sphere (/ 1 0))",
        "(union (for [x (range 0 5 0)] (box)))",
    ] {
        assert!(body(expr).is_err(), "{expr}");
    }
    let mut p = body("(sphere (- 2 a))").unwrap();
    p.params[0].value = 3.;
    assert!(p.refresh().is_err());
}

#[test]
fn union_restores_only_before_another_sibling() {
    let p = body(
        "(rotate [0 a 0] (union (box)
            (translate [0 0 1] (box)) (translate [0 0 2] (box))))",
    )
    .unwrap();
    let opcodes: Vec<_> = p.ops.iter().map(|op| op[0] & 255).collect();
    assert_eq!(
        opcodes,
        [
            ROTATE,
            BOX,
            PUSH_POSITION,
            TRANSLATE,
            BOX,
            POP_POSITION,
            UNION,
            TRANSLATE,
            BOX,
            UNION
        ]
    );
    assert_eq!(p.ops[3][3], 1f32.to_bits());
    assert_eq!(p.ops[7][3], 2f32.to_bits());
    assert_eq!((p.positions, p.distances), (1, 2));
}

#[test]
fn nested_and_wide_unions() {
    let p = body(
        "(union (box) (translate [a 0 0]
            (union (rotate [0 a 0] (sphere)) (box))) (box))",
    )
    .unwrap();
    assert_eq!((p.positions, p.distances), (2, 3));
    // A SKIP, its box and a PUSH_POSITION come before the second operand.
    assert_eq!((p.ops[1][0], p.ops[5][0]), (SKIP, TRANSLATE));
    let wide = body(&format!("(union {})", "(box)".repeat(100))).unwrap();
    assert_eq!((wide.positions, wide.distances), (0, 2));
}

#[test]
fn stack_limits() {
    assert!(include_str!("../trace.wgsl").contains(&format!("const STACK_SIZE = {STACK_SIZE};")));
    let mut positions = "(box)".to_owned();
    let mut distances = positions.clone();
    for _ in 0..STACK_SIZE {
        positions = format!("(union (translate [1 0 0] {positions}) (box))");
        distances = format!("(union (box) {distances})");
    }
    assert_eq!(body(&positions).unwrap().positions, STACK_SIZE);
    assert!(body(&format!("(union (rotate [a 0 0] {positions}) (box))")).is_err());
    assert!(body(&distances).is_err());
}

#[test]
fn sample_matches_gpu_layout() {
    let ops = encode("(defn myshape [rotation] (rotate [0 rotation 0] (box)))")
        .unwrap()
        .ops;
    assert_eq!(ops[0], [1, 0, 1f32.to_bits(), 0]);
    assert_eq!(
        ops[1],
        [2, 0.65f32.to_bits(), 0.65f32.to_bits(), 0.65f32.to_bits()]
    );
    assert_eq!(ops.len(), 2);
}

#[test]
fn nested_transforms_keep_outer_to_inner_order() {
    let ops = encode(
        "; hello\n(defn myshape [a]
            (rotate (vec3 a, -1.5, a) (rotate [0 0 1] (sphere))))",
    )
    .unwrap()
    .ops;
    assert_eq!(
        ops[0],
        [1, 1f32.to_bits(), (-1.5f32).to_bits(), 1f32.to_bits()]
    );
    assert_eq!(ops[1], [1, 0, 0, 1f32.to_bits()]);
    assert_eq!(ops[2], [3, 0.8f32.to_bits(), 0, 0]);
}

#[test]
fn rejects_bad_programs() {
    for body in [
        "(union)",
        "(union (box) a)",
        "(translate [0 1] (sphere))",
        "(rotate [x 0 0] (box))",
        "(rotate [0 a] (box))",
        "(rotate [0 NaN 0] (box))",
        "(sphere -1)",
        "(cube)",
        "(box",
        "(box) (sphere)",
    ] {
        assert!(
            encode(&format!("(defn myshape [a] {body})")).is_err(),
            "{body}"
        );
    }
    assert!(encode("(defn myshape [a] (sphere)) extra").is_err());
}

fn skips(p: &Program) -> Vec<usize> {
    (0..p.ops.len()).filter(|i| p.ops[*i][0] == SKIP).collect()
}
fn numbers(op: &Instruction) -> [f32; 3] {
    [1, 2, 3].map(|i| f32::from_bits(op[i]))
}
fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

const PART: &str =
    "(union (box 0.2) (translate [0.3 0 0] (box 0.2)) (translate [0 0.3 0] (sphere 0.1)) (sphere 0.05) (sphere 0.04))";

#[test]
fn hard_unions_skip_fixed_operands() {
    let p = encode(&format!(
        "(defn myshape [] (union {PART} (translate [5 0 0] {PART})))"
    ))
    .unwrap();
    // The parts' own operands are too short to guard. Only the far part is.
    let [at] = skips(&p)[..] else {
        panic!("{:?}", skips(&p))
    };
    // The count covers the operand and its UNION, which ends the program.
    assert_eq!(at + 3 + p.ops[at][1] as usize, p.ops.len());
    assert_eq!((p.ops[at + 1][0], p.ops[at + 2][0]), (CENTRE, HALF_SIZE));
    // Boxes 0.2 wide at 0 and 0.3 along x, a sphere of radius 0.1 at 0.3 along y.
    assert!(near(numbers(&p.ops[at + 1]), [5.15, 0.15, 0.0]));
    assert!(near(numbers(&p.ops[at + 2]), [0.25, 0.25, 0.1]));
    let bound = p.bound.unwrap();
    assert!(near(bound.centre, [2.65, 0.15, 0.0]));
    assert!(near(bound.half, [2.75, 0.25, 0.1]));

    // A size that follows a parameter moves the boxes when it is refreshed.
    let live = PART.replace("0.2", "s");
    let mut p = encode(&format!(
        "(defn myshape [(s 0.2)] (union {live} (translate [5 0 0] {live})))"
    ))
    .unwrap();
    let [at] = skips(&p)[..] else {
        panic!("{:?}", skips(&p))
    };
    assert!(near(numbers(&p.ops[at + 2]), [0.25, 0.25, 0.1]));
    p.params[0].value = 0.4;
    p.refresh().unwrap();
    assert!(near(numbers(&p.ops[at + 2]), [0.35, 0.3, 0.2]));
    assert!(near(p.bound.unwrap().half, [2.85, 0.3, 0.2]));
    // The whole model, the outer union and its two parts, by nesting level.
    assert_eq!(p.outlines.len(), 4);
    assert_eq!(
        p.outlines.iter().map(|o| o[0][3]).collect::<Vec<_>>(),
        [0., 1., 2., 2.]
    );
    assert!(near(
        [
            p.outlines[3][0][0],
            p.outlines[3][1][0],
            p.outlines[3][2][1]
        ],
        [5.15, 0.35, 0.3]
    ));
}

#[test]
fn turned_operand_is_tested_on_its_own_axes() {
    let beam = "(union (box [4 0.1 0.1]) (sphere 0.2) (sphere 0.21) (sphere 0.22) (sphere 0.23) (sphere 0.24))";
    let p = encode(&format!(
        "(defn myshape [] (union (box) (rotate [0 0 0.7853982] {beam})))"
    ))
    .unwrap();
    let at = skips(&p);
    assert_eq!(at.len(), 2, "{p}");
    // First the box around the turned beam, on the union's axes.
    assert_eq!(p.ops[at[0]][2], 0);
    assert!(near(numbers(&p.ops[at[0] + 2]), [1.584, 1.584, 0.24]));
    // Then, past the ROTATE, the beam's own box. It leaves a distance.
    assert_eq!(p.ops[at[1] - 1][0], ROTATE);
    assert_eq!(p.ops[at[1]][2], 1);
    assert!(near(numbers(&p.ops[at[1] + 2]), [2.0, 0.24, 0.24]));
    // It jumps to the UNION that the outer SKIP jumps past.
    let inner_end = at[1] + 3 + p.ops[at[1]][1] as usize;
    let outer_end = at[0] + 3 + p.ops[at[0]][1] as usize;
    assert_eq!(p.ops[inner_end][0], UNION);
    assert_eq!((inner_end + 1, outer_end), (p.ops.len(), p.ops.len()));
}

#[test]
fn whole_model_rotation_turns_the_bound() {
    let p = encode("(defn myshape [(a 0.3)] (rotate [0 a 0] (box [1 2 3])))").unwrap();
    let bound = p.bound.unwrap();
    assert!(near(bound.half, [0.5, 1.0, 1.5]));
    let mut frame = p.frame(8, 8, true);
    assert_eq!(frame[3], [0.0, 0.3, 0.0, 0.0]);
    assert_eq!(frame[0][3], 1.0);
    frame = p.frame(8, 8, false);
    assert_eq!((frame[1][3], frame[0][3]), (1.0, 0.0));
    // The outline's first half axis is the box's x axis, turned by 0.3.
    let x = p.outlines[0][1];
    assert!(near(
        [x[0], x[1], x[2]],
        [0.5 * 0.3f32.cos(), 0.0, -0.5 * 0.3f32.sin()]
    ));
}

#[test]
fn boxes_follow_each_operation() {
    let half = |expr: &str| {
        let b = body(expr).unwrap().bound.unwrap();
        (b.centre, b.half)
    };
    let is = |expr: &str, centre: [f32; 3], size: [f32; 3]| {
        let (c, h) = half(expr);
        assert!(near(c, centre) && near(h, size), "{expr}: {c:?} {h:?}");
    };
    for (expr, centre, size) in [
        ("(sphere 2)", [0.; 3], [2., 2., 2.]),
        (
            "(translate [1 2 3] (scale 2 (box [1 2 3])))",
            [1., 2., 3.],
            [1., 2., 3.],
        ),
        (
            "(extrude 2 (translate [1 0] (rectangle [1 3])))",
            [1., 0., 0.],
            [0.5, 1.5, 1.],
        ),
        (
            "(extrude 2 (polygon [[0 0] [4 0] [0 2]]))",
            [2., 1., 0.],
            [2., 1., 1.],
        ),
        (
            "(revolve (translate [2 1] (circle 0.5)))",
            [0., 1., 0.],
            [2.5, 0.5, 2.5],
        ),
        ("(offset 0.5 (box [1 1 1]))", [0.; 3], [1., 1., 1.]),
        ("(shell 0.2 (box [1 1 1]))", [0.; 3], [0.6, 0.6, 0.6]),
        (
            "(difference (box [1 2 3]) (sphere 9))",
            [0.; 3],
            [0.5, 1., 1.5],
        ),
        (
            "(intersection (sphere 9) (box [1 2 3]))",
            [0.; 3],
            [0.5, 1., 1.5],
        ),
        (
            "(smooth-union 0.4 (box [1 1 1]) (translate [2 0 0] (box [1 1 1])))",
            [1., 0., 0.],
            [1.6, 0.6, 0.6],
        ),
        // A quarter turn about z swaps the box's x and y.
        (
            "(union (sphere 0.1) (rotate [0 0 1.5707964] (box [1 2 3])))",
            [0.; 3],
            [1., 0.5, 1.5],
        ),
    ] {
        is(expr, centre, size);
    }
}
