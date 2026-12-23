use super::*;

#[test]
fn defaults_keep_their_types_and_can_be_overridden() {
    let p = compile(
        r#"
        (defn block [(size [2 4 6]) (label "a; b [c], \"d\"")] (box size))
        (defn myshape [(name "Brass ring") (r 2)]
            (union (block) (block :label name :size [6 4 2]) (sphere r)))"#,
    )
    .unwrap();
    assert_eq!(p.runtime.params.len(), 1);
    assert_eq!(p.runtime.params[0].name, "r");
    assert_eq!(p.ops[0][1], 1f32.to_bits());
    assert_eq!(p.ops[1][1], 3f32.to_bits());
    assert_eq!(p.ops[3], [SPHERE | 256, 0, 0, 0]);
    let err = compile(r#"(defn myshape [(label "a ; b")] (sphere label))"#).unwrap_err();
    assert!(err.contains("a ; b"));
    assert!(compile(r#"(defn myshape [(label "unfinished)] (box))"#).is_err());
}

#[test]
fn defaults_have_no_parameter_bounds() {
    assert!(compile("(defn myshape [(r 1 0 2)] (sphere r))").is_err());
    let mut p = compile("(defn myshape [(x 1)] (translate [x 0 0] (box)))").unwrap();
    let x = &mut p.runtime.params[0];
    x.value = 200.;
    x.adjust(1.);
    assert!(x.value > 200.);
}

#[test]
fn dump_shows_raw_words_uniform_slots_and_inline_vertices() {
    let listing = body("(rotate [0 a 0] (extrude (* 2 a) (polygon [[0 0] [1 0] [0 1]])))")
        .unwrap()
        .to_string();
    assert!(listing.contains("0000  00000201 00000000 00000000 00000000  ROTATE 0 $a 0"));
    assert!(listing.contains("%1 = (* 2 $a)"));
    assert!(listing.contains("SLAB %1"));
    assert!(listing.contains("POLYGON 3 vertices"));
    assert_eq!(listing.matches("VERTEX").count(), 3);
    assert!(listing.trim_end().ends_with("EXTRUDE"));
}

#[test]
fn wide_union_uses_one_camera_and_preserves_vertical_extent() {
    let p =
        body("(union (translate [-3 0 0] (sphere 1)) (sphere 2) (translate [3 0 0] (sphere 1)))")
            .unwrap();
    assert_eq!(p.fit(512, 512), 4.0 / 1.3);
    assert_eq!(p.fit(1280, 512), 2.0 / 1.3);
    assert_eq!(p.ops.iter().filter(|op| op[0] == UNION).count(), 2);
}

fn body(expr: &str) -> Result<Program> {
    compile(&format!("(defn myshape [a] {expr})"))
}

#[test]
fn construction_folds_values_and_expands_for() {
    let p = compile(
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
fn parameter_updates_leave_code_unchanged() {
    let mut p = compile(
        "(defn myshape [angle (width 2) (factor 0.5)]
       (rotate [0 (* 2 angle) 0] (box [(* width factor) 1 1])))",
    )
    .unwrap();
    let code = p.ops.clone();
    let first = p.runtime.frame(10, 10, 1., 1.).unwrap();
    p.runtime.params[1].value = 4.;
    let second = p.runtime.frame(10, 10, 2., 1.).unwrap();
    let read = |data: &Frame, i: u32| data[1 + i as usize / 4][i as usize % 4];
    assert_eq!(read(&first, code[0][2]), 2.);
    assert_eq!(read(&second, code[0][2]), 4.);
    assert_eq!(read(&first, code[1][1]), 0.5);
    assert_eq!(read(&second, code[1][1]), 1.);
    assert_eq!(code, p.ops);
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
        "(union (for [i (range a)] (box)))",
        "(union (for [x (range 0 5 0)] (box)))",
    ] {
        assert!(body(expr).is_err(), "{expr}");
    }
    let p = body("(sphere (- 1 a))").unwrap();
    assert!(p.runtime.frame(100, 100, 2., 1.).is_err());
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
    assert!(p.camera_scale > 2.0);
}

#[test]
fn nested_and_wide_unions() {
    let p = body(
        "(union (box) (translate [a 0 0]
            (union (rotate [0 a 0] (sphere)) (box))) (box))",
    )
    .unwrap();
    assert_eq!((p.positions, p.distances), (2, 3));
    assert_eq!(p.ops[2][0], TRANSLATE | 256);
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
    let ops = compile("(defn myshape [rotation] (rotate [0 rotation 0] (box)))")
        .unwrap()
        .ops;
    assert_eq!(ops[0], [0x201, 0, 0, 0]);
    assert_eq!(
        ops[1],
        [2, 0.65f32.to_bits(), 0.65f32.to_bits(), 0.65f32.to_bits()]
    );
    assert_eq!(ops.len(), 2);
}

#[test]
fn nested_transforms_keep_outer_to_inner_order() {
    let ops = compile(
        "; hello\n(defn myshape [a]
            (rotate (vec3 a, -1.5, a) (rotate [0 0 1] (sphere))))",
    )
    .unwrap()
    .ops;
    assert_eq!(ops[0], [0x501, 0, (-1.5f32).to_bits(), 0]);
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
            compile(&format!("(defn myshape [a] {body})")).is_err(),
            "{body}"
        );
    }
    assert!(compile("(defn myshape [a] (sphere)) extra").is_err());
}
