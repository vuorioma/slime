use super::*;

/// What a program does, one step after another, with the numbers of the tree:
/// a move, a turn, the instruction, its data, its paint and its combine.
/// Without the SKIPs, and without what saves the position.
fn steps(p: &Program) -> Vec<Instruction> {
    let mut steps = Vec::new();
    for (at, op) in instructions(&p.ops) {
        let word = Word(op[0]);
        let mut rest = p.ops[at + 1..at + length(op)].iter().copied();
        let mut data = |number: u32| {
            let [x, y, z, _] = rest.next().unwrap();
            [number, x, y, z]
        };
        if word.skips() {
            continue;
        }
        let number = word.number();
        let [_, x, y, z] = *op;
        if number == MOVE && [x, y, z] != [0; 3] {
            steps.push([TRANSLATE, x, y, z]);
        }
        if word.positioned() {
            steps.push(data(TRANSLATE));
        }
        if word.rotated() {
            steps.push(data(ROTATE));
        }
        if number != MOVE && number != NOTHING {
            steps.push([number, x, y, z]);
        }
        match number {
            POLYGON | STROKE if corners(op) < x as usize => {
                let two = rest.flat_map(|[a, b, c, d]| [[VERTEX, a, b, 0], [VERTEX, c, d, 0]]);
                steps.extend(two.take(x as usize));
            }
            POLYGON | STROKE => (0..x).for_each(|_| steps.push(data(VERTEX))),
            SWEEP | TAPERED => {
                (0..x).for_each(|i| steps.push(data(if i % 2 == 0 { VERTEX } else { SIDE })))
            }
            ARRAY => steps.push(data(STEP)),
            _ => {}
        }
        steps.extend(word.material().map(|m| [PAINT, m, 0, 0]));
        steps.extend(word.combines().map(simple));
    }
    steps
}
fn count(p: &Program, number: u32) -> usize {
    steps(p).iter().filter(|op| op[0] == number).count()
}

#[test]
fn defaults_keep_their_types_and_can_be_overridden() {
    let p = encode(
        r#"
        (defn block [[size :default [2 4 6]] [label :default "a; b [c], \"d\""]] (box :size size))
        (defn myshape [[name :default "Brass ring"] [r :default 2]]
            (union (block) (block :label name :size [6 4 2]) (sphere :radius r)))"#,
    )
    .unwrap();
    assert_eq!(p.params.len(), 1);
    assert_eq!(p.params[0].name, "r");
    assert_eq!(p.ops[0][1], 1f32.to_bits());
    assert_eq!(p.ops[1][1], 3f32.to_bits());
    assert_eq!(steps(&p)[4], [SPHERE, 2f32.to_bits(), 0, 0]);
    let err =
        encode(r#"(defn myshape [[label :default "a ; b"]] (sphere :radius label))"#).unwrap_err();
    assert!(err.contains("a ; b"));
    assert!(encode(r#"(defn myshape [[label :default "unfinished]] (box))"#).is_err());
}

#[test]
fn defaults_have_no_parameter_bounds() {
    assert!(encode("(defn myshape [[r :default 1 0 2]] (sphere :radius r))").is_err());
    let mut p = encode("(defn myshape [[x :default 1]] (translate [x 0 0] (box)))").unwrap();
    p.params[0].value = 200.;
    p.refresh().unwrap();
    assert_eq!(steps(&p)[0], [TRANSLATE, 200f32.to_bits(), 0, 0]);
}

#[test]
fn a_range_is_for_the_slider_only() {
    let source = "(def most 5)
        (defn table [[legs :default 3 :range [0 most]] [h :range [-1 (* 2 most)] :default 2]] (box :size [legs h 1]))
        (defn myshape [[legs :default 3 :range [0 5]] [h :default 2] [size :default [1 2 3]]
            [t :range [0 10] :default (- 1 1)]] (union (table) (table :legs 9 :h 20) (translate [t legs h] (box :size size))))";
    let p = encode(source).unwrap();
    let ranges: Vec<_> = p.params.iter().map(|p| (p.default, p.range)).collect();
    let range = |a, b| Some([a, b]);
    assert_eq!(
        ranges,
        [(3., range(0., 5.)), (2., None), (0., range(0., 10.))]
    );
    let table = encode_bare(source, "table", Path::new("")).unwrap();
    assert_eq!(table.params[1].range, range(-1., 10.));
    // It changes nothing about the shape, and a value can lie outside.
    let plain = source.replace(":default 3 :range [0 5]", ":default 3");
    assert!(encode(&plain).unwrap().ops == p.ops);
    let mut p = encode(source).unwrap();
    p.params[0].value = 7.0;
    p.params[2].value = -4.5;
    p.refresh().unwrap();
    assert_eq!(p.params[0].range, range(0., 5.));
    // Save writes the default and leaves the range.
    let saved = p.with_defaults(source).unwrap();
    let start = source.find("(defn myshape").unwrap();
    let expected = source[start..]
        .replace(":default 3", ":default 7")
        .replace("(- 1 1)", "-4.5");
    assert_eq!(saved, format!("{}{expected}", &source[..start]));
    assert_eq!(encode(&saved).unwrap().params[0].default, 7.0);
    for (wrong, says) in [
        ("[r :default 1 :range 5]", "lower one first"),
        ("[r :default 1 :range [5 0]]", "lower one first"),
        ("[r :default 1 :range [0 1 2]]", "lower one first"),
        ("[r :default [1 2] :range [0 1]]", "not a number"),
        ("[r :range [0 1]]", "expected a parameter"),
        ("[r 1 :range [0 1]]", "expected a parameter"),
        ("[r :default 1 :default 2]", "expected a parameter"),
        ("[r :default 1 :step 2]", "expected a parameter"),
        ("[r :default 1 :range]", "expected a parameter"),
        ("[]", "expected a parameter"),
        ("[r]", "expected a parameter"),
        ("[r 1]", "expected a parameter"),
        ("(r 1)", "[name :default 1]"),
        ("(r :default 1)", "[name :default 1]"),
    ] {
        let error = encode(&format!("(defn myshape [{wrong}] (box))")).unwrap_err();
        assert!(
            error.starts_with("line 1: ") && error.contains(says),
            "{wrong}: {error}"
        );
    }
}

#[test]
fn chosen_values_replace_defaults_by_name() {
    let source = "(defn myshape [[r :default 2] [lift :default 1]] (translate [0 lift 0] (sphere :radius r)))";
    let chosen = [Parameter {
        name: "lift".into(),
        value: 3.,
        default: 0.,
        switch: false,
        range: None,
    }];
    let p = encode_as(source, "myshape", &chosen, Path::new(""), true).unwrap();
    assert_eq!(steps(&p)[0], [TRANSLATE, 0, 3f32.to_bits(), 0]);
    assert_eq!(steps(&p)[1], [SPHERE, 2f32.to_bits(), 0, 0]);
    // The default stays the file's, so a reset goes back to it.
    assert_eq!((p.params[1].value, p.params[1].default), (3., 1.));
}

#[test]
fn any_function_of_the_file_can_be_built() {
    let source =
        "(defn ball [[r :default 2]] (sphere :radius r))\n(defn pair [] (union (ball) (box)))";
    let mut p = encode_bare(source, "ball", Path::new("")).unwrap();
    // The model is merged into the distance that the interpreter starts with.
    let ball = |r: f32| [[SPHERE, r.to_bits(), 0, 0], simple(UNION)];
    assert_eq!(steps(&p), ball(2.));
    assert_eq!(p.params[0].name, "r");
    // A refresh builds the same function again.
    p.params[0].value = 3.;
    p.refresh().unwrap();
    assert_eq!(steps(&p), ball(3.));
    assert_eq!(
        encode_bare(source, "pair", Path::new(""))
            .unwrap()
            .ops
            .len(),
        2
    );
    let err = encode_with(source, "duck", &[], Path::new("")).unwrap_err();
    assert!(
        err.contains("(defn duck") && err.contains("ball, pair"),
        "{err}"
    );
    let err = encode_with("(defn flat [] (circle))", "flat", &[], Path::new("")).unwrap_err();
    assert!(err.starts_with("flat returns a profile"), "{err}");
}

#[test]
fn defaults_decide_how_an_argument_is_given() {
    let with = |call: &str| {
        encode(&format!(
            "(defn ball [x [r :default 2]] (translate [x 0 0] (sphere :radius r)))\n(defn myshape [] {call})"
        ))
    };
    // Without a default: by position or by name, and never left out.
    assert_eq!(steps(&with("(ball 5)").unwrap())[0][1], 5f32.to_bits());
    assert_eq!(steps(&with("(ball :x 5)").unwrap())[0][1], 5f32.to_bits());
    assert!(with("(ball)").unwrap_err().contains("missing x"));
    // With a default: by name or left out, and never by position.
    assert_eq!(steps(&with("(ball 5 :r 3)").unwrap())[1][1], 3f32.to_bits());
    assert_eq!(steps(&with("(ball 5)").unwrap())[1][1], 2f32.to_bits());
    assert!(with("(ball 5 3)").unwrap_err().contains("by name"));
    // The primitives follow the same rule.
    assert!(with("(sphere 3)").unwrap_err().contains("by name"));
    assert!(with("(box [1 2 3])").unwrap_err().contains("by name"));
    // Nothing calls the function that is drawn, so it needs every default.
    let err = encode_with(
        "(defn ball [r] (sphere :radius r))",
        "ball",
        &[],
        Path::new(""),
    )
    .unwrap_err();
    assert!(err.contains("parameter r has no default"), "{err}");
}

#[test]
fn a_function_cannot_take_a_built_in_name() {
    // The operators are refused before that, as names no definition can have.
    for name in super::eval::BUILT_IN {
        let err = encode(&format!("(defn {name} [] (box))\n(defn myshape [] (box))")).unwrap_err();
        assert!(
            err.contains("is built in") || err.contains("invalid name"),
            "{name}: {err}"
        );
    }
    // Each geometry and arithmetic name in the list is one the evaluator has.
    for name in &super::eval::BUILT_IN[4..] {
        if let Err(err) = encode(&format!("(defn myshape [] (union (box) ({name})))")) {
            assert!(!err.contains("unknown function"), "{name}: {err}");
        }
    }
    assert!(encode("(defn cube [] (box))\n(defn myshape [] (cube))").is_ok());
}

#[test]
fn dump_shows_raw_words_parameters_and_inline_vertices() {
    let program = body("(rotate [0 a 0] (extrude (* 2 a) (polygon [[0 0] [1 0] [0 1]])))").unwrap();
    let summary = program.to_string();
    assert!(summary.contains("parameter  a = 1 (default 1)"));
    // The world box holds the turned model. The clip box is on the model's
    // own axes, a little larger than the model.
    assert!(summary.contains("world box  x -0.841 to 1.382, y 0 to 1, z -1.382 to 0.54"));
    assert!(
        summary.contains("clip box   centre 0.5 0.5 0, half size 0.501 0.501 1.001, turned 0 1 0")
    );
    assert!(!summary.contains("ROTATE"));
    let listing = program.listing().to_string();
    assert!(listing.contains("0000  00800010 00000000 00000000 00000000  MOVE 0 0 0, rotation"));
    assert!(listing.contains("  rotation 0 0.47942555 0 0.87758255"));
    assert!(listing.contains("SLAB 2"));
    assert!(listing.contains("POLYGON 3 corners"));
    // Two in the first record and one in the second.
    assert!(listing.contains("  corners 0 0 1 0") && listing.contains("  corner 0 1\n"));
    assert!(listing.trim_end().ends_with("EXTRUDE, union"));
}

#[test]
fn wide_union_folds_pairwise() {
    let p =
        body("(union (translate [-3 0 0] (sphere :radius 1)) (sphere :radius 2) (translate [3 0 0] (sphere :radius 1)))")
            .unwrap();
    assert_eq!(count(&p, UNION), 3);
}

fn body(expr: &str) -> Result<Program> {
    encode(&format!("(defn myshape [[a :default 1]] {expr})"))
}

#[test]
fn construction_folds_values_and_expands_for() {
    let p = encode(
        "(def width (+ 0.25 0.25))
        (defn bead [x [r :default width]] (translate :offset [x 0 0] (sphere :radius r)))
        (defn myshape [] (let [step (* 2 width)]
            (union (for [i (range 3 -1 -1) j [-1 1]] (bead :r width :x (* j step i))))))",
    )
    .unwrap();
    let xs: Vec<_> = steps(&p)
        .iter()
        .filter(|op| op[0] == TRANSLATE)
        .map(|op| f32::from_bits(op[1]))
        .collect();
    // The two at the origin are not moved.
    assert_eq!(xs, [-3., 3., -2., 2., -1., 1.]);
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
        steps(&p)[0],
        [TRANSLATE, 1f32.to_bits(), 2f32.to_bits(), 7f32.to_bits()]
    );
    assert_eq!(
        steps(&p)[1],
        [BOX, 1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits()]
    );
}

#[test]
fn math_reaches_into_lists_of_vectors() {
    // Both make a sphere at each point, so the points must be the same.
    let same = |new: &str, old: &str| {
        let ops = |points: &str| {
            let source = format!("(for [p {points}] (translate p (sphere)))");
            body(&source)
                .unwrap_or_else(|e| panic!("{points}: {e}"))
                .ops
        };
        assert_eq!(ops(new), ops(old), "{new}");
    };
    // Lists of the same shape go item by item, whatever is in them.
    same(
        "(+ [[1 2 3] [4 5 6]] [[1 1 1] [2 2 2]])",
        "[[2 3 4] [6 7 8]]",
    );
    same("(pick (* [[[1 2 3]] 4] [[[2 2 2]] 1]) 0)", "[[2 4 6]]");
    // A number goes everywhere, and a vector to every vector, also when
    // there are as many vectors as it has numbers.
    same("(* 2 [[1 2 3] [4 5 6]])", "[[2 4 6] [8 10 12]]");
    same("(- [[1 2 3] [4 5 6]])", "[[-1 -2 -3] [-4 -5 -6]]");
    same("(abs [[-1 2 -3]])", "[[1 2 3]]");
    let three = "[[1 2 3] [4 5 6] [7 8 9]]";
    same(
        &format!("(+ {three} [10 0 0])"),
        "[[11 2 3] [14 5 6] [17 8 9]]",
    );
    same(
        &format!("(- [10 0 0] {three})"),
        "[[9 -2 -3] [6 -5 -6] [3 -8 -9]]",
    );
    // From one pose to another.
    same(
        "(let [a [[0 0 0] [2 2 2]] b [[4 0 0] [2 6 2]]] (+ a (* (- b a) 0.5)))",
        "[[2 0 0] [2 4 2]]",
    );
    // What takes vectors takes each of them.
    same("(normalize [[0 5 0] [0 0 -2]])", "[[0 1 0] [0 0 -1]]");
    same("(cross [[1 0 0] [0 1 0]] [0 0 1])", "[[0 -1 0] [1 0 0]]");
    same("[(length [[3 4] [0 2] [1 0]])]", "[[5 2 1]]");
    same("[(dot [[1 2 3] [4 5 6] [0 0 1]] [1 0 2])]", "[[7 16 2]]");
    for wrong in [
        "(+ [[1 2 3] [4 5 6]] [[1 1 1]])",
        "(+ [[1 2 3]] [1 2])",
        "(dot [[1 2 3]] 2)",
        "(+ [[1 2 3]] (sphere))",
    ] {
        assert!(
            body(&format!("(for [p {wrong}] (translate p (sphere)))")).is_err(),
            "{wrong}"
        );
    }
}

#[test]
fn rotate_turns_points_like_shapes() {
    let place = |source: &str| {
        let p = body(source).unwrap_or_else(|e| panic!("{source}: {e}"));
        let at = steps(&p)
            .into_iter()
            .find(|op| op[0] == TRANSLATE)
            .unwrap_or_else(|| panic!("{source}"));
        [1, 2, 3].map(|i| f32::from_bits(at[i]))
    };
    let near = |new: &str, old: &str| {
        let (a, b) = (place(new), place(old));
        assert!(
            (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5),
            "{new}: {a:?}, but {old}: {b:?}"
        );
    };
    // A sphere at a turned point is where the turned sphere at the point is.
    for turn in ["[0.7 0 0]", "[0 0.7 0]", "[0 0 0.7]", "[0.4 -1.1 2.5]"] {
        near(
            &format!("(translate (rotate {turn} [1 2 3]) (sphere))"),
            &format!("(rotate {turn} (translate [1 2 3] (sphere)))"),
        );
    }
    near(
        "(extrude 1 (translate (rotate 0.7 [1 2]) (circle)))",
        "(extrude 1 (rotate 0.7 (translate [1 2] (circle))))",
    );
    let at = |p: &str| format!("(translate {p} (sphere))");
    near(&at("(rotate [0 0 (/ pi 2)] [1 2 3])"), &at("[-2 1 3]"));
    // Lists of points, however deep.
    let deep = "(rotate [(/ pi 2) 0 0] [[[1 2 3] [4 5 6]] [7 8 9]])";
    near(&at(&format!("(pick (pick {deep} 0) 1)")), &at("[4 -6 5]"));
    near(&at(&format!("(pick {deep} 1)")), &at("[7 -9 8]"));
    for (wrong, why) in [
        ("(rotate 1 [1 2 3])", "three angles"),
        ("(rotate 1 (sphere))", "three angles"),
        ("(rotate [0 1 0] [1 2])", "one angle"),
        ("(rotate [0 1 0] (circle))", "one angle"),
        ("(rotate [0 1 0] 5)", "a point"),
        ("(rotate [0 1 0] [[1 2 3] 5])", "a point"),
        ("(rotate [0 1 0] [[1 2 3] (sphere)])", "a point"),
        ("(rotate [0 1 0] [1 2 3 4])", "not 4"),
        ("(rotate [0 1 0] [])", "no shapes"),
        ("(rotate [0 1 0])", "missing argument"),
    ] {
        let error = body(&at(wrong)).err().unwrap();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

#[test]
fn axes_are_where_look_at_puts_x_y_and_z() {
    let place = |source: &str| {
        let p = body(source).unwrap_or_else(|e| panic!("{source}: {e}"));
        let at = steps(&p).into_iter().find(|op| op[0] == TRANSLATE);
        at.map_or([0.0; 3], |at| [1, 2, 3].map(|i| f32::from_bits(at[i])))
    };
    let near = |a: &str, b: &str| {
        let (p, q) = (place(a), place(b));
        let same = (0..3).all(|i| (p[i] - q[i]).abs() < 1e-5);
        assert!(same, "{a}: {p:?}, but {b}: {q:?}");
    };
    // Also straight up and down, where up says nothing.
    for way in [
        "[0 0 -1]",
        "[0 0 1]",
        "[1 0 0]",
        "[-2 0 0]",
        "[0 3 0]",
        "[0 -3 0]",
        "[0.3 -0.8 0.5]",
        "[-4 7 -2]",
        "[0.001 -1 0]",
    ] {
        let put = "(+ (* 1 x) (* 2 y) (* 3 z))";
        let look = format!("(look-at {way} (translate [1 2 3] (sphere)))");
        near(
            &format!("(let [[x y z] (axes {way})] (translate {put} (sphere)))"),
            &look,
        );
        // dot goes the other way.
        near(
            &format!("(let [a (axes {way}) [x y z] a] (translate (dot a {put}) (sphere)))"),
            "(translate [1 2 3] (sphere))",
        );
    }
    let at = |list: &str| body(&format!("(for [p {list}] (translate p (sphere)))"));
    let ops = |list: &str| at(list).unwrap_or_else(|e| panic!("{list}: {e}")).ops;
    for (new, old) in [
        ("(axes [0 0 -5])", "[[1 0 0] [0 1 0] [0 0 1]]"),
        ("(axes [2 0 0])", "[[0 0 1] [0 1 0] [-1 0 0]]"),
        ("(axes :up [1 0 0] [0 0 -1])", "[[0 -1 0] [1 0 0] [0 0 1]]"),
    ] {
        assert_eq!(ops(new), ops(old), "{new}");
    }
    for (wrong, why) in [
        ("(axes [0 0 0])", "the length"),
        ("(axes [1 0])", "3 vector components"),
        ("(axes :up [0 2 0] [0 1 0])", "in one line"),
    ] {
        let error = at(wrong).err().unwrap();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

#[test]
fn a_taper_gives_the_size_at_the_far_end() {
    let ops = |expr: &str| body(expr).unwrap_or_else(|e| panic!("{expr}: {e}")).ops;
    // The width changes evenly, and each piece knows the one at its start.
    let p = body("(sweep :taper 3 (polyline [[0 0 0] [2 0 0] [4 0 0] [4 4 0]]) (circle :radius 1))");
    let p = p.unwrap();
    let steps = steps(&p);
    let numbers = |op: &[u32; 4]| [1, 2, 3].map(|i| f32::from_bits(op[i]));
    let of = |kind: u32| steps.iter().filter(move |op| op[0] == kind).map(numbers);
    let points: Vec<_> = of(VERTEX).collect();
    let corners = [[0.0; 3], [2.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0]];
    assert_eq!(points, corners);
    let sides = of(SIDE).map(|[x, y, z]| x.hypot(y).hypot(z));
    assert_eq!(sides.collect::<Vec<_>>(), [1.0, 1.5, 2.0]);
    let whole = steps.iter().find(|op| op[0] == TAPERED).unwrap();
    assert_eq!(f32::from_bits(whole[2]), 3.0);

    // Copies along a path get the same sizes.
    let copies = |taper: &str| {
        ops(&format!(
            "(populate :count 5 :taper {taper} (sphere :radius 0.1) (polyline [[0 0 0] [4 0 0]]))"
        ))
    };
    assert_eq!(copies("0.5"), copies("[[0 1] [1 0.5]]"));
    let each = "(for [[x r] [[0 1] [1 2] [2 3] [3 2] [4 1]]] (translate [x 0 0] (scale r (sphere :radius 0.1))))";
    assert_eq!(copies("[[0 1] [0.5 3] [1 1]]").len(), ops(each).len());
}

#[test]
fn count_is_the_size_of_a_list() {
    let sphere = |x: &str| body(&format!("(translate [0 {x} 0] (sphere))"));
    for (list, size) in [
        ("[]", "0"),
        ("[7 8 9]", "3"),
        ("[[1 2 3] [4 5 6]]", "2"),
        ("[(sphere) [] 1]", "3"),
        ("(range 5)", "5"),
    ] {
        let ops = |x: &str| sphere(x).unwrap_or_else(|e| panic!("{x}: {e}")).ops;
        assert_eq!(ops(&format!("(count {list})")), ops(size), "{list}");
    }
    for wrong in [
        "(count 5)",
        "(count (sphere))",
        "(count)",
        "(count [1] [2])",
    ] {
        assert!(sphere(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn reach_moves_a_point_and_bends_the_rest() {
    use super::reach::reach;
    type Points = Vec<[f64; 3]>;
    let distance = |a: [f64; 3], b: [f64; 3]| {
        let square = |i: usize| (a[i] - b[i]) * (a[i] - b[i]);
        (square(0) + square(1) + square(2)).sqrt()
    };
    let near = |a: &Points, b: &Points, what: &str| {
        assert_eq!(a.len(), b.len());
        let same = a.iter().zip(b).all(|(a, b)| distance(*a, *b) < 1e-6);
        assert!(same, "{what}: {a:?} and {b:?}");
    };
    // A leg that bends both ways, with toes, one that bends evenly and one
    // that is not flat.
    let zigzag = vec![
        [0.0, 0.6, 0.38],
        [0.0, 0.4, 0.24],
        [0.0, 0.22, 0.5],
        [0.0, 0.045, 0.42],
        [0.0, 0.035, 0.35],
    ];
    let arch = vec![
        [0.0, 0.0, 0.0],
        [0.4, 0.5, 0.0],
        [1.0, 0.5, 0.0],
        [1.2, 0.0, 0.0],
    ];
    let twisted = vec![
        [0.1, 0.2, 0.3],
        [0.5, 0.4, 0.3],
        [0.7, 0.4, 0.8],
        [0.9, 0.9, 0.9],
    ];
    for points in [&zigzag, &arch, &twisted] {
        let end = points[3];
        near(&reach(end, 3, points).unwrap(), points, "already there");
        let size = distance(points[0], end);
        // Round in small steps, nearer and farther.
        let target = |i: usize| {
            let turn = i as f64 * std::f64::consts::TAU / 2000.0;
            let d = 0.15 * size;
            [
                end[0] + d * turn.sin(),
                end[1] + d * (2.0 * turn).sin(),
                end[2] + d * turn.cos(),
            ]
        };
        let mut before = reach(target(0), 3, points).unwrap();
        for i in 1..=2000 {
            let moved = reach(target(i), 3, points).unwrap();
            assert_eq!(moved[0], points[0]);
            assert!(distance(moved[3], target(i)) < 1e-9, "{i}: {moved:?}");
            for k in 1..points.len() {
                let (old, new) = (
                    distance(points[k - 1], points[k]),
                    distance(moved[k - 1], moved[k]),
                );
                assert!((old - new).abs() < 1e-9, "{i}: bone {k}");
                let jump = distance(before[k], moved[k]);
                assert!(jump < 0.02 * size, "{i}: point {k} jumped {jump}");
            }
            before = moved;
        }
    }
    // Too far: straight, toward the target. Too near: as near as it gets.
    let elbow = vec![[0.0; 3], [2.0, 0.1, 0.0], [2.5, 0.0, 0.0]];
    let (a, b) = (distance(elbow[0], elbow[1]), distance(elbow[1], elbow[2]));
    let far = reach([0.0, 0.0, 9.0], 2, &elbow).unwrap();
    near(
        &far,
        &vec![[0.0; 3], [0.0, 0.0, a], [0.0, 0.0, a + b]],
        "far",
    );
    let close = reach([0.0, 0.0, 0.1], 2, &elbow).unwrap();
    assert!((distance(close[0], close[2]) - (a - b)).abs() < 1e-6);
    // One bone only turns, also straight back.
    let bone = vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
    let back = reach([-3.0, 0.0, 0.0], 1, &bone).unwrap();
    near(
        &back,
        &vec![[0.0; 3], [-1.0, 0.0, 0.0], [-1.0, 1.0, 0.0]],
        "back",
    );

    let at = |list: &str| body(&format!("(for [p {list}] (translate p (sphere)))"));
    let ops = |list: &str| at(list).unwrap_or_else(|e| panic!("{list}: {e}")).ops;
    assert_eq!(
        ops("(reach [0 2 0] 1 [[0 0 0] [1 0 0] [1 0 1]])"),
        ops("[[0 0 0] [0 1 0] [0 1 1]]")
    );
    // In 2D the points stay in 2D.
    body("(extrude 1 (stroke (polyline (reach [0 1] 2 [[0 0] [1 0.2] [2 0]]))))").unwrap();
    for (wrong, why) in [
        ("(reach [0 1 0] 0 [[0 0 0] [1 0 0]])", "from 1 to 1"),
        ("(reach [0 1 0] 2 [[0 0 0] [1 0 0]])", "from 1 to 1"),
        ("(reach [0 1 0] 0.5 [[0 0 0] [1 0 0]])", "whole number"),
        ("(reach [0 1 0] 1 [])", "list of points"),
        ("(reach [0 1 0] 1 [1 2 3])", "list of points"),
        ("(reach [0 1] 1 [[0 0 0] [1 0 0]])", "3 numbers each"),
        ("(reach [0 1 0] 1 [[0 0 0] [1 0]])", "3 numbers each"),
        (
            "(reach [0 1 0] 2 [[0 0 0] [1 0 0] [2 0 0]])",
            "straight line",
        ),
        ("(reach [0 1 0] 1)", "missing argument"),
    ] {
        let error = at(wrong).err().unwrap();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

#[test]
fn interpolate_finds_the_values_between() {
    let sphere = |x: &str| body(&format!("(translate [0 {x} 0] (sphere))"));
    let same = |new: &str, old: &str| {
        let ops = |x: &str| sphere(x).unwrap_or_else(|e| panic!("{x}: {e}")).ops;
        assert_eq!(ops(new), ops(old), "{new}");
    };
    let table = "[[1 10] [2 20] [4 0]]";
    // Before the first and after the last it stays the same.
    for (x, y) in [(-5, 10), (1, 10), (2, 20), (3, 10), (4, 0), (9, 0)] {
        same(&format!("(interpolate {table} {x})"), &y.to_string());
    }
    same(&format!("(interpolate {table} 1.25)"), "12.5");
    same(
        &format!("(interpolate :ease \"linear\" {table} 1.25)"),
        "12.5",
    );
    same(
        &format!("(interpolate :ease \"smooth\" {table} 1.25)"),
        "11.5625",
    );
    same(&format!("(interpolate :ease \"smooth\" {table} 2)"), "20");
    same("(interpolate [[3 7]] 0)", "7");
    // Two at the same number are a jump.
    let jump = "[[0 1] [1 1] [1 5] [2 5]]";
    same(&format!("(interpolate {jump} 0.99)"), "1");
    same(&format!("(interpolate {jump} 1)"), "5");
    same("(interpolate [[0 1] [0 5]] 0)", "5");
    // Whole lists, however deep.
    let lists = "(interpolate [[0 [[0 0 0] 2]] [1 [[4 8 2] 6]]] 0.5)";
    same(&format!("(pick (pick {lists} 0) 1)"), "4");
    same(&format!("(pick {lists} 1)"), "4");
    // A mistake shows at every number, also far from it.
    for (wrong, why) in [
        ("[]", "at least one"),
        ("[1 2]", "[number value]"),
        ("[[0 1 2]]", "[number value]"),
        ("[[0 1] [2 1] [1 1]]", "1 is after 2"),
        ("[[0 1] [1 1] [2 [1 2]]]", "the value at 2"),
        ("[[0 1] [1 (sphere)]]", "the value at 0"),
    ] {
        let error = sphere(&format!("(interpolate {wrong} 0)")).err().unwrap();
        assert!(error.contains(why), "{wrong}: {error}");
    }
    let error = sphere("(interpolate :ease \"smoth\" [[0 1]] 0)")
        .err()
        .unwrap();
    assert!(error.contains("ease can be"), "{error}");
    assert!(sphere("(interpolate [[0 1]] [0 1])").is_err());
}

#[test]
fn interpolate_morphs_between_shapes() {
    let ops = |x: &str| body(x).unwrap_or_else(|e| panic!("{x}: {e}")).ops;
    let (a, b, c) = ("(box)", "(translate [3 0 0] (sphere :radius 2))", "(torus)");
    let at = |x: &str| ops(&format!("(interpolate [[0 {a}] [1 {b}] [2 {c}]] {x})"));
    // At a stop and outside of them there is one shape and no morph.
    for (x, one) in [("-1", a), ("0", a), ("1", b), ("2", c), ("7", c)] {
        assert_eq!(at(x), ops(one), "{x}");
    }
    let morph = at("0.25");
    let numbers: Vec<_> = instructions(&morph)
        .filter(|(_, op)| Word(op[0]).number() == MORPH)
        .map(|(_, op)| f32::from_bits(op[1]))
        .collect();
    assert_eq!(numbers, [0.25]);
    // It is never outside of both.
    let p = body(&format!("(interpolate [[0 {a}] [1 {b}]] 0.5)")).unwrap();
    let bound = p.bound.unwrap();
    let ends = [-1.0, 1.0].map(|side| bound.centre[0] + side * bound.half[0]);
    assert!(ends[0] >= -0.66 && ends[1] <= 5.01, "{ends:?}");
    // Lists are unions, profiles go too, and what is made can be used again.
    for right in [
        "(interpolate [[0 [(box) (sphere)]] [1 (torus)]] 0.5)",
        "(extrude 1 (interpolate [[0 (circle)] [1 (rectangle)]] 0.5))",
        "(difference (interpolate [[0 (box)] [1 (sphere)]] 0.5) (cylinder :radius 0.2))",
        "(ring 5 (translate [3 0 0] (interpolate [[0 (box)] [1 (sphere)]] 0.5)))",
    ] {
        assert!(body(right).is_ok(), "{right}");
    }
    for (wrong, why) in [
        ("[[0 (sphere)] [1 (circle)]]", "a profile beside a solid"),
        ("[[0 (sphere)] [1 2]]", "the value at 1"),
        ("[[0 (sphere)] [1 []]]", "no shapes"),
        ("[[0 (sphere)] [1 (card \"leaf.png\")]]", "a card is flat"),
    ] {
        let error = body(&format!("(interpolate {wrong} 0.5)")).err().unwrap();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

#[test]
fn parameter_values_are_written_into_the_records() {
    let mut p = encode(
        "(defn myshape [[angle :default 1] [width :default 2] [factor :default 0.5] [count :default 2]]
       (rotate [0 (* 2 angle) 0] (union (for [i (range count)] (box :size [(* width factor) 1 1])))))",
    )
    .unwrap();
    assert_eq!(steps(&p)[0], [ROTATE, 0, 1f32.sin().to_bits(), 0]);
    assert_eq!(
        steps(&p)[1],
        [BOX, 0.5f32.to_bits(), 0.5f32.to_bits(), 0.5f32.to_bits()]
    );
    assert_eq!(count(&p, BOX), 2);
    p.params[0].value = 2.;
    p.params[1].value = 4.;
    // A parameter can also decide how many shapes there are.
    p.params[3].value = 3.;
    p.refresh().unwrap();
    assert_eq!(steps(&p)[0], [ROTATE, 0, 2f32.sin().to_bits(), 0]);
    assert_eq!(steps(&p)[1][1], 1f32.to_bits());
    assert_eq!(count(&p, BOX), 3);
    assert_eq!(p.params[1].default, 2.);

    // A value that cannot be encoded leaves the program as it was.
    p.params[1].value = -1.;
    assert!(p.refresh().is_err());
    assert_eq!(count(&p, BOX), 3);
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
        "(box :size [2 1])",
        "(sphere :radius 1 :radius 2)",
        "(difference (box))",
        "(circle)",
        "(extrude 1 (polygon [[0 0] [1 0]]))",
        "(sphere :radius (/ 1 0))",
        "(union (for [x (range 0 5 0)] (box)))",
    ] {
        assert!(body(expr).is_err(), "{expr}");
    }
    let mut p = body("(sphere :radius (- 2 a))").unwrap();
    p.params[0].value = 3.;
    assert!(p.refresh().is_err());
}

#[test]
fn a_moved_shape_takes_one_instruction() {
    let p = body(
        "(rotate [0 a 0] (union (box)
            (translate [0 0 1] (box)) (paint (material) (translate [0 0 2] (box)))))",
    )
    .unwrap();
    let plain = without_skips(&p.ops);
    let words: Vec<_> = instructions(&plain).map(|(_, op)| op[0]).collect();
    let (union, position, rotation) = (1 << 18, 1 << 22, 1 << 23);
    assert_eq!(
        words,
        [
            MOVE | rotation,
            BOX | union,
            BOX | union | position,
            BOX | union | position | 1 << 6
        ]
    );
    let moves = steps(&p).into_iter().filter(|op| op[0] == TRANSLATE);
    let far: Vec<_> = moves.map(|op| f32::from_bits(op[3])).collect();
    assert_eq!(far, [1.0, 2.0]);
    // Nothing has to come back from where a shape is.
    assert_eq!((p.positions, p.distances), (0, 2));
}

#[test]
fn moves_and_sizes_of_a_shape_are_worked_out() {
    let at = |expr: &str| steps(&body(expr).unwrap());
    // Turned a quarter about z, 3 along x is 3 along y.
    let p = at("(translate [1 0 0] (rotate [0 0 1.5707964] (translate [3 0 0] (scale 2 (sphere :radius 0.5)))))");
    assert!(near(numbers(&p[0]), [1.0, 3.0, 0.0]));
    assert!(near(numbers(&p[1]), [0.0, 0.0, 0.5f32.sqrt()]));
    assert_eq!(p[2], instruction(SPHERE, &[1.0]));
    // Lengths in the scaled space are scaled, counts and arcs are not.
    let p = at("(scale 3 (shell 0.2 (offset 0.1 (box :size 1))))");
    assert_eq!(numbers(&p[1])[0], 0.3);
    assert_eq!((f32::from_bits(p[2][1]), p[2][2]), (0.3, 1));
    let p = at("(extrude 1 (scale 2 (stroke :width 0.5 (polyline [[0 0] [1 0] [1 1]]))))");
    assert_eq!(p[1], [STROKE, 3, 0.5f32.to_bits(), 0]);
    assert_eq!(numbers(&p[4]), [2.0, 2.0, 0.0]);
    // A capsule is a ball with a length.
    let p = at("(capsule :radius 0.5 :height 3)");
    assert_eq!(p[0], instruction(SPHERE, &[0.5, 1.0]));
}

#[test]
fn what_a_jump_passes_over_belongs_to_its_run() {
    // The parts are long enough for a SKIP. What follows one is outside.
    let row = "(union (for [i (range 12)] (translate [(* i 2) 0 0] (box :size 1))))";
    let p = body(&format!(
        "(union (sphere) (paint (material) :region {row} (translate [0 3 0] {row})) (mirror [0 1 0] (translate [0 9 0] {row})))"
    ))
    .unwrap();
    let plain = Program {
        ops: without_skips(&p.ops).into(),
        ..p.clone()
    };
    assert!(p.ops.len() > plain.ops.len() + 6);
    let points: Vec<_> = (0..400)
        .map(|i| i as f32)
        .map(|i| {
            [
                (i * 0.37) % 26.0 - 1.0,
                (i * 1.13) % 24.0 - 12.0,
                (i * 0.71) % 4.0 - 2.0,
            ]
        })
        .collect();
    assert_eq!(
        measure::distances(&p, &points),
        measure::distances(&plain, &points)
    );
}

#[test]
fn nested_and_wide_unions() {
    let p = body(
        "(union (box) (translate [a 0 0]
            (union (rotate [0 a 0] (sphere)) (box))) (box))",
    )
    .unwrap();
    // A union inside a union merges into the same distance.
    assert_eq!((p.positions, p.distances), (1, 2));
    let wide = body(&format!("(union {})", "(box)".repeat(100))).unwrap();
    assert_eq!((wide.positions, wide.distances), (0, 2));
}

#[test]
fn every_boolean_can_be_smooth() {
    for (name, a, b) in [
        ("union", 1f32, 1f32),
        ("intersection", -1.0, -1.0),
        ("difference", -1.0, 1.0),
    ] {
        let hard = body(&format!("({name} (box) (sphere))")).unwrap();
        let smooth = |p: &Program| -> Vec<Instruction> {
            let all = instructions(&p.ops).filter(|(_, op)| Word(op[0]).number() == SMOOTH);
            all.map(|(_, op)| [0, op[1], op[2], op[3]]).collect()
        };
        assert!(smooth(&hard).is_empty());
        // A width of 0 is a hard edge.
        for zero in ["0", "-0.0"] {
            let p = body(&format!("({name} :smooth {zero} (box) (sphere))")).unwrap();
            assert_eq!(p.ops, hard.ops);
        }
        let p = body(&format!("({name} (box) (sphere) (box) :smooth 0.5)")).unwrap();
        let step = [0, 0.5f32.to_bits(), a.to_bits(), b.to_bits()];
        assert_eq!(smooth(&p), [step; 2]);
        assert!(p
            .listing()
            .to_string()
            .contains(&format!("SMOOTH {name}, 0.5 wide")));
        for wrong in ["-0.1", "[1 2]", "(box)"] {
            for blend in ["smooth", "bevel"] {
                let source = format!("({name} :{blend} {wrong} (box) (sphere))");
                assert!(body(&source).is_err(), "{source}");
            }
        }
        // A bevel is the same step with its width below 0.
        let p = body(&format!("({name} (box) (sphere) (box) :bevel 0.5)")).unwrap();
        let step = [0, (-0.5f32).to_bits(), a.to_bits(), b.to_bits()];
        assert_eq!(smooth(&p), [step; 2]);
        let listing = p.listing().to_string();
        assert!(listing.contains(&format!("SMOOTH {name} with a bevel, 0.5 wide")));
        let p = body(&format!("({name} :bevel 0 (box) (sphere))")).unwrap();
        assert_eq!(p.ops, hard.ops);
        let both = body(&format!("({name} :bevel 0.1 :smooth 0.1 (box) (sphere))"));
        assert!(both.unwrap_err().contains("one of them"));
    }
    assert!(body("(smooth-union 0.1 (box) (sphere))").is_err());
}

// Each shape in a smooth union adds to the bulge of those before it, and what
// is outside its box is not drawn.
#[test]
fn a_blend_of_many_shapes_stays_in_its_box() {
    for count in [2, 3, 12, 40] {
        let p = body(&format!(
            "(union :smooth 0.8 (for [i (range {count})] (box :size [4 0.2 4])))"
        ))
        .unwrap();
        let top = p.bound.unwrap().half[1];
        let points: Vec<_> = (0..200).map(|i| [0.0, 0.01 * i as f32, 0.0]).collect();
        let distances = measure::distances(&p, &points);
        let filled = points.iter().zip(&distances).filter(|(_, d)| **d < 0.0);
        let highest = filled.map(|(p, _)| p[1]).fold(0.0, f32::max);
        assert!(highest <= top, "{count}: {highest} is above {top}");
        // And the box is no larger than it has to be.
        assert!(top < highest + 0.02, "{count}: {top} is far above {highest}");
    }
}

#[test]
fn stack_limits() {
    assert!(include_str!("../trace.wgsl").contains(&format!("const STACK_SIZE = {STACK_SIZE};")));
    let mut positions = "(box)".to_owned();
    let mut distances = positions.clone();
    // The innermost shape is moved without saving the position.
    for _ in 0..=STACK_SIZE {
        positions = format!("(union (translate [1 0 0] {positions}) (box))");
        distances = format!("(union :smooth 0.1 (box) {distances})");
    }
    assert_eq!(body(&positions).unwrap().positions, STACK_SIZE);
    assert!(body(&format!("(union (rotate [a 0 0] {positions}) (box))")).is_err());
    assert!(body(&distances).is_err());
}

#[test]
fn sample_matches_gpu_layout() {
    let ops = encode("(defn myshape [[rotation :default 1]] (rotate [0 rotation 0] (box)))")
        .unwrap()
        .ops;
    // The first example of INSTRUCT.md is this one, turned otherwise.
    let half = 0.65f32.to_bits();
    let (sin, cos) = 0.5f32.sin_cos();
    assert_eq!(ops[0], [0x00840001, half, half, half]);
    assert_eq!(ops[1], [0, sin.to_bits(), 0, cos.to_bits()]);
    assert_eq!(ops.len(), 2);
}

#[test]
fn nested_transforms_keep_outer_to_inner_order() {
    let both = "; hello\n(defn myshape [[a :default 1]]
            (rotate [a, -1.5, a] (rotate [0 0 1] (translate [1 2 3] (sphere)))))";
    let p = encode(both).unwrap();
    let at = bounds::rotated(
        bounds::rotated([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]),
        [1.0, -1.5, 1.0],
    );
    assert!(near(numbers(&steps(&p)[0]), at));
    assert_eq!(p.ops.len(), 3);
    // A sample on the ball's centre is as deep as it gets.
    assert!((measure::distances(&p, &[at])[0] + 0.8).abs() < 1e-5);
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
        "(sphere :radius -1)",
        "(cube)",
        "(box",
        "(box) (sphere)",
    ] {
        assert!(
            encode(&format!("(defn myshape [[a :default 1]] {body})")).is_err(),
            "{body}"
        );
    }
    assert!(encode("(defn myshape [[a :default 1]] (sphere)) extra").is_err());
}

fn skips(p: &Program) -> Vec<usize> {
    let skips = instructions(&p.ops).filter(|(_, op)| Word(op[0]).skips());
    skips.map(|(at, _)| at).collect()
}
/// The boxes that are tested: centre, half size, and the record that a SKIP
/// goes on with.
fn boxes(p: &Program) -> Vec<([f32; 3], [f32; 3], usize)> {
    let read = |at: usize| {
        let ([word, _, x, y], [z, a, b, c]) = (p.ops[at], p.ops[at + 1]);
        let end = at + 2 + Word(word).jump();
        let floats = |v: [u32; 3]| v.map(f32::from_bits);
        (floats([x, y, z]), floats([a, b, c]), end)
    };
    skips(p).into_iter().map(read).collect()
}
fn numbers(op: &Instruction) -> [f32; 3] {
    [1, 2, 3].map(|i| f32::from_bits(op[i]))
}
fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

const PART: &str =
    "(union (box :size 0.2) (translate [0.3 0 0] (box :size 0.2)) (translate [0 0.3 0] (sphere :radius 0.1)) (sphere :radius 0.05) (sphere :radius 0.04))";

#[test]
fn hard_unions_skip_fixed_operands() {
    let p = encode(&format!(
        "(defn myshape [] (union {PART} (translate [5 0 0] {PART})))"
    ))
    .unwrap();
    // Boxes 0.2 wide at 0 and 0.3 along x, a sphere of radius 0.1 at 0.3 along
    // y. The far part is the last operand, so passing it ends the program.
    let far = |p: &Program, half: [f32; 3]| {
        let mut all = boxes(p).into_iter();
        all.any(|(c, h, end)| near(h, half) && c[0] > 5.0 && end == p.ops.len())
    };
    assert!(far(&p, [0.25, 0.25, 0.1]), "{:?}", boxes(&p));
    // No box is tested twice in a row, and none around the whole model.
    assert!(boxes(&p).iter().all(|(_, half, _)| half[0] < 2.0));
    let tests = boxes(&p);
    assert!(tests.windows(2).all(|pair| pair[0] != pair[1]));
    let bound = p.bound.unwrap();
    assert!(near(bound.centre, [2.65, 0.15, 0.0]));
    assert!(near(bound.half, [2.75, 0.25, 0.1]));

    // A size that follows a parameter moves the boxes when it is refreshed.
    let live = PART.replace("0.2", "s");
    let mut p = encode(&format!(
        "(defn myshape [[s :default 0.2]] (union {live} (translate [5 0 0] {live})))"
    ))
    .unwrap();
    assert!(far(&p, [0.25, 0.25, 0.1]));
    p.params[0].value = 0.4;
    p.refresh().unwrap();
    assert!(far(&p, [0.35, 0.3, 0.2]));
    assert!(near(p.bound.unwrap().half, [2.85, 0.3, 0.2]));
    // The whole model, the outer union and its two parts, by nesting level.
    assert!(p.outlines.is_empty());
    p.outline().unwrap();
    assert_eq!(p.outlines.len(), 4);
    assert_eq!(
        p.outlines.iter().map(|o| o[0][3]).collect::<Vec<_>>(),
        [0., 1., 2., 2.]
    );
    assert_eq!([0, 1, 2].map(|depth| p.boxes_to(depth)), [1, 2, 4]);
    assert_eq!((p.deepest(), p.clear_depth()), (2, 2));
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
    let beam = "(union (box :size [4 0.1 0.1]) (sphere :radius 0.2) (sphere :radius 0.21) (sphere :radius 0.22) (sphere :radius 0.24))";
    let p = encode(&format!(
        "(defn myshape [] (union (box) (rotate [0 0 0.7853982] {beam})))"
    ))
    .unwrap();
    let turn = p.ops.iter().position(|op| op[0] & 63 == MOVE).unwrap();
    // First the box around the turned beam, on the union's axes. Then, past
    // the turn, the beam's own box. Both pass the whole beam.
    let [first, second] = boxes(&p)[..] else {
        panic!("{}", p.listing());
    };
    assert_eq!(skips(&p), [turn - 2, turn + 2]);
    assert!(near(first.1, [1.4495689, 1.4495689, 0.24]));
    assert!(near(second.1, [2.0, 0.24, 0.24]));
    assert_eq!([first.2, second.2], [p.ops.len(); 2]);
}

#[test]
fn long_unions_and_cutters_are_tested_in_groups() {
    let row = "(for [i (range 64)] (translate [i 0 0] (union (box :size 0.5) (sphere :radius 0.3) (circle-rod))))";
    let source = |body: &str| {
        encode(&format!(
            "(defn circle-rod [] (extrude 0.9 (circle :radius 0.1)))\n(defn myshape [] {body})"
        ))
        .unwrap()
    };
    // Half of the row is passed with one test, and then half of the rest.
    let p = source(&format!("(union {row})"));
    let longest = boxes(&p)
        .iter()
        .map(|(_, half, _)| half[0])
        .fold(0.0, f32::max);
    assert!((14.0..18.0).contains(&longest), "{longest}");
    assert!(p.positions <= 2 && p.distances <= 4, "{p}");
    // Cutters count where they reach deeper than the surface is away, and a
    // smooth union reaches farther by the width of its blend.
    let p = source(&format!("(difference (box :size 9) {row})"));
    assert!(skips(&p)
        .iter()
        .all(|at| Word(p.ops[*at][0]).number() == SKIP_CUT));
    let p = source(&format!("(union :smooth 0.25 (box :size 9) {row})"));
    assert!(skips(&p)
        .iter()
        .any(|at| p.ops[*at][1] == 0.25f32.to_bits()));
    let p = source(&format!("(difference :smooth 0.25 (box :size 9) {row})"));
    assert!(!skips(&p).is_empty());
    assert!(skips(&p).iter().all(|at| {
        Word(p.ops[*at][0]).number() == SKIP_CUT && p.ops[*at][1] == 0.25f32.to_bits()
    }));
    // An operand of an intersection counts however far away it is.
    let p = source(&format!("(intersection (box :size 9) (union {row}) (box))"));
    let first = skips(&p)[0];
    assert!(p.ops[..first].iter().any(|op| op[0] & 63 == BOX));
}

#[test]
fn boxes_come_level_by_level() {
    // The first part is nested deeper than the second.
    let deep = "(union (sphere) (translate [3 0 0] (union (box) (sphere))))";
    let mut p = encode(&format!(
        "(defn myshape [] (union {deep} (translate [9 0 0] (union (box) (sphere)))))"
    ))
    .unwrap();
    p.outline().unwrap();
    let levels: Vec<_> = p.outlines.iter().map(|o| o[0][3]).collect();
    assert!(levels.is_sorted(), "{levels:?}");
    assert_eq!(p.boxes_to(p.deepest()), p.outlines.len());
}

#[test]
fn whole_model_rotation_turns_the_bound() {
    let mut p =
        encode("(defn myshape [[a :default 0.3]] (rotate [0 a 0] (box :size [1 2 3])))").unwrap();
    let bound = p.bound.unwrap();
    assert!(near(bound.half, [0.5, 1.0, 1.5]));
    let frame = p.frame(8, 8);
    assert_eq!(frame[3], [0.0, 0.3, 0.0, 0.0]);
    assert_eq!(frame[1][3], 1.0);
    // The outline's first half axis is the box's x axis, turned by 0.3.
    p.outline().unwrap();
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
        ("(sphere :radius 2)", [0.; 3], [2., 2., 2.]),
        (
            "(translate [1 2 3] (scale 2 (box :size [1 2 3])))",
            [1., 2., 3.],
            [1., 2., 3.],
        ),
        (
            "(extrude 2 (translate [1 0] (rectangle :size [1 3])))",
            [1., 0., 0.],
            [0.5, 1.5, 1.],
        ),
        (
            "(extrude 2 (polygon [[0 0] [4 0] [0 2]]))",
            [2., 1., 0.],
            [2., 1., 1.],
        ),
        (
            "(revolve (translate [2 1] (circle :radius 0.5)))",
            [0., 1., 0.],
            [2.5, 0.5, 2.5],
        ),
        ("(offset 0.5 (box :size [1 1 1]))", [0.; 3], [1., 1., 1.]),
        ("(shell 0.2 (box :size [1 1 1]))", [0.; 3], [0.6, 0.6, 0.6]),
        (
            "(difference (box :size [1 2 3]) (sphere :radius 9))",
            [0.; 3],
            [0.5, 1., 1.5],
        ),
        (
            "(intersection (sphere :radius 9) (box :size [1 2 3]))",
            [0.; 3],
            [0.5, 1., 1.5],
        ),
        (
            "(union :smooth 0.4 (box :size [1 1 1]) (translate [2 0 0] (box :size [1 1 1])))",
            [1., 0., 0.],
            [1.6, 0.6, 0.6],
        ),
        // A quarter turn about z swaps the box's x and y.
        (
            "(union (sphere :radius 0.1) (rotate [0 0 1.5707964] (box :size [1 2 3])))",
            [0.; 3],
            [1., 0.5, 1.5],
        ),
    ] {
        is(expr, centre, size);
    }
}

#[test]
fn paint_marks_a_solid_with_a_material_slot() {
    let p = encode(
        "(def moss (material :color [0.2 0.5 0.1] :roughness 0.9))
         (def stone (material :color [0.5 0.5 0.5] :metallic 0.25))
         (defn myshape []
           (union (paint moss (box)) (paint stone (translate [1 0 0] (box :size 1)))))",
    )
    .unwrap();
    // The interpreter gets the number of the slot: 2 for the second material.
    let made = steps(&p);
    assert_eq!(made[made.len() - 2], [PAINT, 2, 0, 0]);
    assert!(p.listing().to_string().contains("material 2, union"));
    // A region is measured before the paint, and never while a ray looks for
    // the surface.
    let shape = "(union (box) (translate [3 0 0] (sphere)))";
    let region = "(union (for [i (range 9)] (translate [i 0 0] (box :size 0.5))))";
    let painted = body(&format!(
        "(paint (material) :region {region} :blend 0.25 {shape})"
    ))
    .unwrap();
    let start = painted.ops.iter().position(|op| op[0] == REGION).unwrap();
    assert_eq!(painted.ops[start][2], 0.25f32.to_bits());
    let end = start + painted.ops[start][1] as usize;
    assert_eq!(
        painted.ops[end],
        [NOTHING | 1 << 6, 0.25f32.to_bits(), 1, 0]
    );
    assert!(painted.fades() && painted.listing().to_string().contains("REGION in the next"));
    let places: Vec<_> = (0..50).map(|i| [i as f32 * 0.1, 0.4, 0.7]).collect();
    let plain = body(shape).unwrap();
    assert_eq!(
        measure::distances(&painted, &places),
        measure::distances(&plain, &places)
    );
    assert_eq!(painted.span, plain.span);
    let hard = body(&format!("(paint (material) :region {region} {shape})")).unwrap();
    assert!(!hard.fades());
    for (expr, why) in [
        (
            "(paint (material) :blend 0.2 (box))",
            "the edge of its :region",
        ),
        ("(paint (material) :region (circle) (box))", "is a solid"),
        (
            "(paint (material) :region (box) :blend -1 (box))",
            "negative",
        ),
    ] {
        let error = body(expr).unwrap_err();
        assert!(error.contains(why), "{expr}: {error}");
    }
    let moss = Material {
        color: Color::Rgb([0.2, 0.5, 0.1]),
        roughness: 0.9,
        ..Material::default()
    };
    let stone = Material {
        color: Color::Rgb([0.5; 3]),
        metallic: 0.25,
        ..Material::default()
    };
    assert_eq!(p.materials, [Material::default(), moss, stone]);
    assert!(p
        .to_string()
        .contains("material   1: color 0.2 0.5 0.1, roughness 0.9, metallic 0"));
    // Emission is only in the material: the program stays the same.
    let giving = |light: &str| {
        encode(&format!(
            "(defn myshape [] (paint (material :roughness 0.9 {light}) (box)))"
        ))
    };
    let (plain, lamp) = (
        giving("").unwrap(),
        giving(":emission [0.25 0.5 0]").unwrap(),
    );
    assert_eq!(plain.materials[1].emission, [0.0; 3]);
    assert_eq!(lamp.materials[1].emission, [0.25, 0.5, 0.0]);
    assert_eq!(plain.ops, lamp.ops);
    assert!(lamp.to_string().contains("metallic 0, emission 0.25 0.5 0"));
    assert!(!plain.to_string().contains("emission"));
    // Paint changes neither the shape nor its box.
    let p = encode("(defn myshape [] (paint (material) (translate [1 0 0] (box :size 1))))");
    let p = p.unwrap();
    assert_eq!(p.span, [[0.5, -0.5, -0.5], [1.5, 0.5, 0.5]]);
    // A material that equals one in use shares its slot, the default too.
    let made = steps(&p);
    assert_eq!(made[made.len() - 2], [PAINT, 0, 0, 0]);
    let p = encode(
        "(defn tile [x] (paint (material :color [1 0 0]) (translate [x 0 0] (box))))
         (defn myshape [] (union (for [x (range 8)] (tile x))))",
    );
    assert_eq!(p.unwrap().materials.len(), 2);
    let four = "(union (for [i (range 4095)] (paint (material :roughness (/ i 9600)) (box))))";
    for (body, why) in [
        ("(paint 1 (box))", "not a slot number"),
        ("(paint [1 0 0] (box))", "needs a material"),
        ("(extrude 1 (paint (material) (circle)))", "needs a solid"),
        ("(paint (box))", "needs a material"),
        ("(paint (material))", "missing argument"),
        (
            "(paint (material :color [1 0]) (box))",
            "color needs [r g b]",
        ),
        ("(paint (material :color [1 0 2]) (box))", "from 0 to 1"),
        ("(paint (material :color \"\") (box))", "empty"),
        (
            "(paint (material :roughness 1.5) (box))",
            "roughness goes from 0 to 1",
        ),
        (
            "(paint (material :color \"a.png\" :mapping \"cube\") (box))",
            "can only be \"triplanar\"",
        ),
        (
            "(paint (material :mapping \"triplanar\") (box))",
            "mapping is for a texture",
        ),
        (
            "(paint (material :offset [0.5 0.5]) (box))",
            "offset is for a texture",
        ),
        (
            "(paint (material :color \"a.png\" :offset 0.5) (box))",
            "offset needs [x y]",
        ),
        ("(paint (material :orm 1) (box))", "orm needs the path"),
        (
            "(paint (material :ior 1.33) (box))",
            "ior is for a material with transmission",
        ),
        (
            "(paint (material :transmission 1 :ior 0.5) (box))",
            "ior goes from 1 to 4",
        ),
        (
            "(paint (material :metallic -1) (box))",
            "metallic goes from 0 to 1",
        ),
        (
            "(paint (material :emission 1) (box))",
            "emission needs [r g b]",
        ),
        (
            "(paint (material :emission [-1 0 0]) (box))",
            "is 0 or more",
        ),
        (
            "(paint (material :shine 1) (box))",
            "unexpected argument :shine",
        ),
        (
            "(paint (material :color [1 0 0] :color [0 1 0]) (box))",
            "duplicate argument :color",
        ),
        ("(paint (material [1 0 0]) (box))", "too many positional"),
        (four, "4094 materials besides the default"),
        ("(paint (material :scale 0) (box))", "scale"),
    ] {
        let err = encode(&format!("(defn myshape [] {body})")).unwrap_err();
        assert!(err.contains(why), "{body}: {err}");
    }
    assert!(encode("(defn paint [] (box)) (defn myshape [] (paint))").is_err());
    assert!(encode("(defn material [] (box)) (defn myshape [] (material))").is_err());
}

#[test]
fn array_repeats_a_shape_along_a_step() {
    let p = encode("(defn myshape [] (array :count 4 :axis [2 0 0] (box :size 1)))").unwrap();
    // From the first copy to the fourth.
    assert_eq!(p.span, [[-0.5, -0.5, -0.5], [6.5, 0.5, 0.5]]);
    // The shape is there twice, whatever the count.
    let listing = p.listing().to_string();
    assert_eq!(listing.matches("BOX").count(), 2);
    assert!(listing.contains("ARRAY 4 copies, the nearest"));
    assert!(listing.contains("ARRAY 4 copies, the second nearest"));
    let far = encode("(defn myshape [] (array 1000000 [0 3 0] (box :size 1)))").unwrap();
    assert_eq!(far.ops.len(), p.ops.len());
    // The fraction of a count is dropped.
    let p = encode("(defn myshape [] (array 2.9 [2 0 0] (box :size 1)))").unwrap();
    assert_eq!(p.span[1][0], 2.5);
    // One copy is the shape itself.
    let one = encode("(defn myshape [] (array :count 1 :axis [2 0 0] (box :size 1)))").unwrap();
    assert_eq!(one.ops.len(), 1);
    // A shape off its origin is as wide as it is, not as far as it reaches.
    encode("(defn myshape [] (array 3 [1 0 0] (translate [5 0 0] (box :size 1))))").unwrap();
    // Profiles repeat too, and arrays nest into grids.
    let grid = "(array 3 [0 0 2] (array 3 [2 0 0] (extrude 1 (array 2 [0.5 0] (circle :radius 0.2)))))";
    let p = encode(&format!("(defn myshape [] {grid})")).unwrap();
    assert_eq!(p.span, [[-0.2, -0.2, -0.5], [4.7, 0.2, 4.5]]);
    for (body, why) in [
        ("(array 0.5 [1 0 0] (box))", "count from 1"),
        ("(array 2000000 [1 0 0] (box))", "count from 1"),
        ("(array 2 [0 0 0] (box))", "axis"),
        ("(array 2 [1 0] (box))", "3 vector components"),
        ("(array 2 [1 0 0] (box :size 1.5))", "overlap"),
        ("(array 2 [1 0 0])", "missing argument"),
    ] {
        let err = encode(&format!("(defn myshape [] {body})")).unwrap_err();
        assert!(err.contains(why), "{body}: {err}");
    }
}

#[test]
fn a_string_for_a_color_is_the_path_of_an_image() {
    let folder = std::env::temp_dir().join(format!("slime-texture-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("images")).unwrap();
    // Two pixels: red, then blue.
    let png = crate::png::bytes(2, 1, &[255, 0, 0, 0, 0, 255]);
    std::fs::write(folder.join("images/stripes.png"), png).unwrap();
    let source = "(defn myshape [] (paint (material :color \"images/stripes.png\") (box)))";
    let p = encode_with(source, "myshape", &[], &folder);
    std::fs::remove_dir_all(&folder).unwrap();
    let p = p.unwrap();
    assert_eq!(
        p.materials[1].color,
        Color::Texture("images/stripes.png".into())
    );
    let image = p.images[1].as_ref().unwrap();
    assert_eq!((image.width, image.height), (2, 1));
    assert_eq!(image.rgba, [255, 0, 0, 255, 0, 0, 255, 255]);
    assert!(p.to_string().contains("texture images/stripes.png, 2 x 1"));
}

#[test]
fn what_is_not_there_is_green() {
    let source = "(defn myshape [] (union
        (paint (material :color \"no.png\" :scale 3) (box))
        (translate [2 0 0] (paint (material :color \"no.png\" :orm \"none.png\") (box)))))";
    let p = encode_with(source, "myshape", &[], &std::env::temp_dir()).unwrap();
    assert_eq!(p.missing, ["no.png", "none.png"]);
    let green = |m: &Material| matches!(m.color, Color::Rgb([r, g, b]) if g > 0.9 && r + b < 0.2);
    assert!(p.materials[1..].iter().all(green));
    assert!(p.images.iter().chain(&p.maps).all(Option::is_none));
    assert!(p.to_string().contains("missing    no.png"));
}

#[test]
fn an_orm_map_makes_the_numbers_factors() {
    let folder = std::env::temp_dir().join(format!("slime-orm-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    crate::png::write(&folder.join("orm.png"), 1, 1, &[255, 128, 0]).unwrap();
    let source = "(defn myshape [] (union
        (paint (material :orm \"orm.png\" :offset [0.5 0.5]) (box))
        (translate [2 0 0] (paint (material :roughness 0.5 :metallic 0 :orm \"orm.png\") (box)))))";
    let p = encode_with(source, "myshape", &[], &folder);
    std::fs::remove_dir_all(&folder).unwrap();
    let p = p.unwrap();
    let numbers = |i: usize| (p.materials[i].roughness, p.materials[i].metallic);
    assert_eq!((numbers(1), numbers(2)), ((1.0, 1.0), (0.5, 0.0)));
    assert_eq!(p.layers().0.len(), 1);
    assert_eq!(p.layers().1, [None, None, None, None, Some(0), Some(0)]);
    assert!(p.to_string().contains("orm orm.png"));
}

#[test]
fn many_materials_can_show_parts_of_one_image() {
    let folder = std::env::temp_dir().join(format!("slime-atlas-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    crate::png::write(&folder.join("atlas.png"), 1, 1, &[9; 3]).unwrap();
    // More than there can be images.
    let source = "(defn myshape [] (union (for [i (range 300)]
        (translate [(* i 2) 0 0] (paint (material :color \"atlas.png\" :offset [(/ i 300) 0.5]) (box))))))";
    let p = encode_with(source, "myshape", &[], &folder);
    std::fs::remove_dir_all(&folder).unwrap();
    let p = p.unwrap();
    assert_eq!(p.materials.len(), 301);
    assert_eq!(p.materials[151].offset, [0.5, 0.5]);
    assert_eq!(crate::texture::layers(&p.images).0.len(), 1);
    assert!(p.to_string().contains("offset 0.5 0.5"));
}

#[test]
fn if_and_comparisons_choose_during_construction() {
    let size = |expr: &str| {
        let p = body(&format!("(box :size {expr})")).map_err(|e| panic!("{expr}: {e}"));
        2.0 * f32::from_bits(p.unwrap().ops[0][1])
    };
    for (expr, expected) in [
        ("(if (< 1 2) 3 4)", 3.),
        ("(if (> 1 2) 3 4)", 4.),
        ("(if (= 2 2) 3 4)", 3.),
        ("(if (<= 2 2) 3 4)", 3.),
        ("(if (>= 1 2) 3 4)", 4.),
        // Only the branch that is taken is evaluated.
        ("(if true 3 (/ 1 0))", 3.),
        ("(+ 1 (mod 7 3))", 2.),
        ("(mod -1 3)", 2.),
        ("(+ 1 (mod 4 2))", 1.),
        ("(mod 2.75 1)", 0.75),
        ("(floor 2.9)", 2.),
        ("(+ 5 (floor -0.5))", 4.),
        ("(dot (floor [1.5 2.5]) [1 1])", 3.),
    ] {
        assert!(
            (size(expr) - expected).abs() < 1e-6,
            "{expr}: {}",
            size(expr)
        );
    }
    // Without an else, nothing is added to a list of shapes.
    let p = body("(union (for [i (range 9)] (if (= (mod i 2) 0) (translate [i 0 0] (box)))))");
    assert_eq!(count(&p.unwrap(), BOX), 5);
    // A function can call itself, as long as that ends.
    let tower = |n: i32| {
        encode(&format!(
            "(defn tower [n] (union (box) (if (> n 1) (translate [0 1 0] (scale 0.9 (tower (- n 1)))))))
             (defn myshape [] (tower {n}))"
        ))
    };
    assert_eq!(count(&tower(5).unwrap(), BOX), 5);
    assert!(tower(1000).is_err());
    for wrong in [
        "(if)",
        "(if a)",
        "(if a (box))",
        "(if [true] (box))",
        "(mod 1 0)",
        "(union (if false (box)))",
    ] {
        assert!(body(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn booleans_are_values_of_their_own() {
    let holds = |test: &str| {
        let p = body(&format!("(if {test} (sphere) (box))"));
        count(&p.unwrap_or_else(|e| panic!("{test}: {e}")), SPHERE) == 1
    };
    for test in [
        "true",
        "(not false)",
        "(not (< 2 1))",
        "(and true)",
        "(and true (< 1 2) (= 1 1))",
        "(or false (> 1 2) true)",
        "(let [on (< 1 2)] on)",
        "(pick [false true] 1)",
        // Whole values.
        "(= [1 [2 3]] [1 [2 3]])",
        "(not (= [1 2] [1 3]))",
        "(not (= [1 2] [1 2 3]))",
        "(= \"a\" \"a\")",
        "(= true (< 1 2))",
        // The rest is not evaluated once it is decided.
        "(not (and false (/ 1 0)))",
        "(or true (pick [] 0))",
    ] {
        assert!(holds(test), "{test}");
    }
    assert!(!holds("(and true false)") && !holds("(or false false)"));
    for (wrong, why) in [
        ("1", "expected true or false, got the number 1"),
        ("(and true 1)", "got the number 1"),
        ("(or [])", "got a list"),
        ("(not 0)", "got the number 0"),
        ("(and)", "at least one test"),
        ("(not true false)", "too many"),
        ("(< [1 5] 3)", "< compares two numbers"),
        ("(< true false)", "< compares two numbers"),
        ("(= 1 true)", "not a number and a boolean"),
        ("(= [1] 1)", "not a list and a number"),
        ("(= (box) (box))", "cannot compare a shape"),
        ("(= 1 (* 1 (< 1 2)))", "got true"),
        ("(let [true 1] true)", "true is a value"),
    ] {
        let error = body(&format!("(if {wrong} (box))")).expect_err(wrong);
        assert!(error.contains(why), "{wrong}: {error}");
    }
    // As a parameter: by default, by name, and remembered apart from numbers.
    let source = "(defn part [[open :default true]] (if open (sphere) (box)))
        (defn show [x] (if (= x true) (sphere) (box)))
        (defn myshape [[lit :default false] [n :default 1]]
          (union (part) (part :open false) (show true) (show lit)))";
    let mut p = encode(source).unwrap();
    assert_eq!((count(&p, SPHERE), count(&p, BOX)), (2, 2));
    // The viewer can switch it, and saves it as a boolean.
    assert!(p.params[0].switch && p.params[0].value == 0.0);
    p.params[0].value = 1.0;
    p.refresh().unwrap();
    assert_eq!((count(&p, SPHERE), count(&p, BOX)), (3, 1));
    assert!(p.to_string().contains("lit = true (default false)"));
    let saved = p.with_defaults(source).unwrap();
    assert_eq!(
        saved,
        source.replace("[lit :default false]", "[lit :default true]")
    );
    // What was chosen for a boolean is not for a number of the same name.
    let number = "(defn myshape [[lit :default 0.5]] (sphere :radius lit))";
    let q = encode_as(number, "myshape", &p.params, Path::new(""), true).unwrap();
    assert_eq!(q.params[0].value, 0.5);
    let error = known("myshape", &q.params, &p.params[..1]).unwrap_err();
    assert!(error.contains("a number, not true"), "{error}");
    let error = known("myshape", &p.params, &q.params).unwrap_err();
    assert!(error.contains("true or false, not 0.5"), "{error}");
    assert!(known("myshape", &q.params, &p.params[1..])
        .unwrap_err()
        .contains("no such"));
}

#[test]
fn random_numbers_follow_from_their_seed() {
    let values = |expr: &str| {
        let p = body(&format!(
            "(union (for [i (range 500)] (translate [{expr} 0 0] (box))))"
        ));
        let ops = steps(&p.unwrap());
        let moves = ops.iter().filter(|op| op[0] == TRANSLATE);
        moves.map(|op| f32::from_bits(op[1])).collect::<Vec<_>>()
    };
    let unit = values("(randf 0 1 i)");
    assert_eq!(unit, values("(randf 0 1 i)"));
    assert!(unit.iter().all(|x| (0.0..1.0).contains(x)));
    let mean = unit.iter().sum::<f32>() / 500.0;
    assert!((mean - 0.5).abs() < 0.05, "{mean}");
    // A list is a seed too, and another one than its first number.
    let other = values("(randf 0 1 [i 1])");
    assert!(unit.iter().zip(&other).filter(|(a, b)| a == b).count() < 3);
    // The same numbers between other ends, in any order.
    for (low, high) in [(2.0, 6.0), (-3.0, -1.0), (1.0, -1.0), (4.0, 4.0)] {
        let some = values(&format!("(randf {low} {high} i)"));
        let near = |(x, u): (&f32, &f32)| (x - (low + u * (high - low))).abs() < 1e-5;
        assert!(some.iter().zip(&unit).all(near), "{low} {high}");
    }
    // Whole numbers, both ends included, about as many of each.
    let dice = values("(randn 1 6 i)");
    for side in 1..=6 {
        let count = dice.iter().filter(|x| **x == side as f32).count();
        assert!((50..120).contains(&count), "{side}: {count}");
    }
    assert!(values("(randn -2 -2 i)").iter().all(|x| *x == -2.0));
    for wrong in [
        "(randf)",
        "(randf 1)",
        "(randf 0 1)",
        "(randf [0 0] 1 1)",
        "(randn 1 6)",
        "(randn 6 1 a)",
        "(randn 1.5 3 a)",
        "(randf 0 1 \"a\")",
    ] {
        assert!(body(&format!("(box :size {wrong})")).is_err(), "{wrong}");
    }
}

#[test]
fn a_list_of_shapes_is_their_union() {
    let row = "(for [x [0 2 4]] (translate [x 0 0] (box :size 1)))";
    let profiles = "(for [x [2 4 6]] (translate [x 0] (circle)))";
    for (outer, list) in [
        ("(paint (material) LIST)", row),
        ("(translate [1 0 0] LIST)", row),
        ("(rotate [0 1 0] LIST)", row),
        ("(scale 2 LIST)", row),
        ("(offset 0.1 LIST)", row),
        ("(shell 0.1 LIST)", row),
        ("(array 2 [0 3 0] LIST)", row),
        ("(ring 3 LIST)", row),
        ("(mirror [0 1 0] LIST)", row),
        ("(extrude 1 LIST)", profiles),
        ("(revolve LIST)", profiles),
        ("(sweep (polyline [[0 0 0] [0 0 1]]) LIST)", profiles),
    ] {
        let given = body(&outer.replace("LIST", list)).unwrap();
        let union = body(&outer.replace("LIST", &format!("(union {list})"))).unwrap();
        assert_eq!(given.ops, union.ops, "{outer}");
    }
    // Also what the whole model is, and what a difference cuts from.
    assert_eq!(
        body(row).unwrap().ops,
        body(&format!("(union {row})")).unwrap().ops
    );
    let cut = body(&format!("(difference {row} (sphere :radius 0.2))")).unwrap();
    assert_eq!(count(&cut, DIFFERENCE), 1);
    assert!(body("(paint (material) [])")
        .unwrap_err()
        .contains("no shapes"));
    assert!(body("(translate [1 0 0] [(box) 3])").is_err());
}

#[test]
fn new_primitives_have_tight_boxes() {
    for (expr, low, high) in [
        ("(cylinder :radius 1 :height 4)", [-1., -2., -1.], [1., 2., 1.]),
        ("(cone :radius 2 :height 3 :top 1)", [-2., -1.5, -2.], [2., 1.5, 2.]),
        (
            "(torus :radius 2 :tube 0.5)",
            [-2.5, -0.5, -2.5],
            [2.5, 0.5, 2.5],
        ),
        // The height counts the round ends.
        ("(capsule :radius 0.5 :height 3)", [-0.5, -1.5, -0.5], [0.5, 1.5, 0.5]),
        (
            "(cylinder :radius 1 :from [0 1 0] :to [0 5 0])",
            [-1., 1., -1.],
            [1., 5., 1.],
        ),
        (
            "(cylinder :radius 1 :from [2 0 0] :to [6 0 0])",
            [2., -1., -1.],
            [6., 1., 1.],
        ),
        (
            "(capsule :radius 1 :from [0 0 0] :to [0 0 -4])",
            [-1., -1., -5.],
            [1., 1., 1.],
        ),
        (
            "(cone :radius 1 :from [0 3 0] :to [0 0 0])",
            [-1., 0., -1.],
            [1., 3., 1.],
        ),
        // A beam: as wide as it is level, and as thick as it is not.
        (
            "(box :size [2 1] :from [0 0 0] :to [0 0 6])",
            [-1., -0.5, 0.],
            [1., 0.5, 6.],
        ),
        (
            "(box :size [2 1] :from [0 0 0] :to [0 6 0])",
            [-1., 0., -0.5],
            [1., 6., 0.5],
        ),
        // The profile is a floor plan along y, and stands upright along x.
        (
            "(extrude 4 :axis [0 1 0] (translate [5 2] (rectangle :size [2 1])))",
            [4., -2., 1.5],
            [6., 2., 2.5],
        ),
        (
            "(extrude 4 :axis [1 0 0] (translate [5 2] (rectangle :size [2 1])))",
            [-2., 1.5, 4.],
            [2., 2.5, 6.],
        ),
        (
            "(extrude 4 :axis [0 0 -1] (translate [5 2] (rectangle :size [2 1])))",
            [4., 1.5, -2.],
            [6., 2.5, 2.],
        ),
        (
            "(extrude :from [0 0 1] :to [0 0 4] (rectangle :size [2 1]))",
            [-1., -0.5, 1.],
            [1., 0.5, 4.],
        ),
        (
            "(extrude 1 (stroke :width 0.5 (polyline [[0 0] [3 0] [3 2]])))",
            [-0.25, -0.25, -0.5],
            [3.25, 2.25, 0.5],
        ),
        (
            "(mirror [1 0 0] (translate [3 0 0] (box :size 2)))",
            [-4., -1., -1.],
            [4., 1., 1.],
        ),
        (
            "(ring 4 (translate [3 0 0] (box :size 2)))",
            [-4., -1., -4.],
            [4., 1., 4.],
        ),
    ] {
        let p = body(expr).unwrap_or_else(|e| panic!("{expr}: {e}"));
        assert!(
            near(p.span[0], low) && near(p.span[1], high),
            "{expr}: {:?}",
            p.span
        );
    }
    for (expr, why) in [
        ("(cylinder :radius 0)", "radius"),
        ("(cylinder 1 2)", "too many positional"),
        ("(cylinder :from [0 0 0])", "go together"),
        ("(cylinder :from [0 0 0] :to [0 0 0])", "same point"),
        (
            "(cylinder :height 2 :from [0 0 0] :to [0 1 0])",
            "comes from :from and :to",
        ),
        ("(sphere :from [0 0 0] :to [0 1 0])", "unexpected argument"),
        ("(torus :from [0 0 0] :to [0 1 0])", "unexpected argument"),
        (
            "(box :size [1 2 3] :from [0 0 0] :to [0 1 0])",
            "[width thickness]",
        ),
        ("(cone :radius 0)", "radius"),
        ("(cone :radius 1 :top -1)", "negative"),
        (
            "(extrude 2 :from [0 0 0] :to [0 1 0] (circle))",
            "expected a shape",
        ),
        ("(extrude 2 :axis [0 0 0] (circle))", "axis"),
        (
            "(extrude :axis [0 1 0] :from [0 0 0] :to [0 1 0] (circle))",
            "not both",
        ),
        (
            "(extrude 1 (stroke (polyline [[0 0]])))",
            "2 different points",
        ),
        ("(stroke (polyline [[0 0] [1 0]]))", "profile"),
    ] {
        let err = body(expr).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn rings_and_mirrors_fold_when_the_copies_stay_apart() {
    let spheres = |expr: &str| {
        let p = body(expr).unwrap_or_else(|e| panic!("{expr}: {e}"));
        count(&p, SPHERE)
    };
    // Two evaluations for any number of copies that stay in their slices.
    assert_eq!(spheres("(ring 6 (translate [2 0 0] (sphere :radius 0.5)))"), 2);
    assert_eq!(
        spheres("(ring 100000 (translate [90000 0 0] (sphere :radius 0.5)))"),
        2
    );
    assert_eq!(
        spheres("(ring :count 6.8 (translate [0 0 -2] (sphere :radius 0.5)))"),
        2
    );
    // Every copy when they do not.
    assert_eq!(spheres("(ring 6 (translate [2 0 0] (sphere :radius 1.5)))"), 6);
    assert_eq!(spheres("(ring 5 (sphere :radius 1))"), 5);
    assert_eq!(spheres("(ring 1 (sphere :radius 1))"), 1);
    assert!(body("(ring 5000 (sphere))")
        .unwrap_err()
        .contains("overlap"));
    assert!(body("(ring 0 (sphere))")
        .unwrap_err()
        .contains("count from 1"));
    let p = body("(extrude 1 (ring 5 (translate [2 0] (circle :radius 0.5))))").unwrap();
    assert!(p
        .listing()
        .to_string()
        .contains("RING 5 copies, the second nearest"));
    // A mirrored shape is measured once if it stays on its side.
    assert_eq!(
        spheres("(mirror [1 0 0] (translate [2 0 0] (sphere :radius 1)))"),
        1
    );
    assert_eq!(
        spheres("(mirror [1 0 0] (translate [-2 0 0] (sphere :radius 2)))"),
        1
    );
    assert_eq!(
        spheres("(mirror [1 0 0] (translate [0.5 0 0] (sphere :radius 1)))"),
        2
    );
    assert!(body("(mirror [0 0 0] (sphere))").is_err());
    assert!(body("(mirror [1 0] (sphere))").is_err());
}

#[test]
fn a_sweep_carries_its_profile_around_corners() {
    let sides = |points: &str| {
        let p = body(&format!(
            "(sweep (polyline {points}) (rectangle :size [0.4 0.2]))"
        ));
        let ops = steps(&p.unwrap());
        let sides = ops.iter().filter(|op| op[0] == SIDE);
        sides.map(numbers).collect::<Vec<_>>()
    };
    // x stays level on a level path, however it turns.
    for side in sides("[[0 0 0] [2 0 0] [2 0 3] [-1 0 5]]") {
        assert!(side[1].abs() < 1e-6, "{side:?}");
        assert!((side[0].hypot(side[2]) - 1.0).abs() < 1e-5);
    }
    // Up a wall: the turn is about x, so x stays.
    assert_eq!(sides("[[0 0 0] [0 0 2] [0 2 2]]"), [[1., 0., 0.]; 2]);
    // A point that repeats the one before does not count.
    assert_eq!(sides("[[0 0 0] [0 0 2] [0 0 2]]").len(), 1);
    for (expr, why) in [
        ("(sweep (polyline [[0 0 0] [1 0 0]]) (box))", "2D profile"),
        (
            "(sweep (polyline [[0 0 0] [1 0 0] [0 0 0]]) (circle))",
            "straight back",
        ),
        ("(sweep (polyline [[0 0 0]]) (circle))", "2 different points"),
        ("(sweep (polyline [[0 0] [1 0]]) (circle))", "curve in 3D"),
        ("(sweep :taper -1 (polyline [[0 0 0] [1 0 0]]) (circle))", "negative"),
        (
            "(sweep :taper 0.5 (polyline [[0 0 0] [1 0 0] [1 0 1] [0 0 0]]) (circle))",
            "closed path",
        ),
        (
            "(sweep :taper [[0 1] [1 0.5]] (polyline [[0 0 0] [1 0 0]]) (circle))",
            "one number",
        ),
        (
            "(populate :count 2 :taper [1 0.5] (sphere) (polyline [[0 0 0] [1 0 0]]))",
            "a list of",
        ),
        (
            "(populate :count 2 :taper [] (sphere) (polyline [[0 0 0] [1 0 0]]))",
            "a list of",
        ),
        (
            "(populate :count 2 :taper [[0 1] [1 -1]] (sphere) (polyline [[0 0 0] [1 0 0]]))",
            "negative",
        ),
        (
            "(populate :count 2 :taper [[0 1] [2 1.5]] (sphere) (polyline [[0 0 0] [1 0 0]]))",
            "from 0 to 1",
        ),
        (
            "(populate :count 2 :taper [[0 1] [0.5 2] [0.5 3]] (sphere) (polyline [[0 0 0] [1 0 0]]))",
            "0.5 is after 0.5",
        ),
        ("(extrude 1 :taper [[0 1] [1 2]] (circle))", "one number"),
    ] {
        let err = body(expr).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn lists_can_be_read_and_unpacked() {
    let same = |new: &str, old: &str| {
        let ops = |expr: &str| body(expr).unwrap_or_else(|e| panic!("{expr}: {e}")).ops;
        assert_eq!(ops(new), ops(old), "{new}");
    };
    same("(box :size (pick [3 4 5] 1))", "(box :size 4)");
    // An item can be anything.
    same("(pick [(box) (sphere)] 1)", "(sphere)");
    same("(box :size (pick (pick [[1 2] [3 4]] 1) 0))", "(box :size 3)");
    same(
        "(union (for [[x r] [[1 2] [3 4]]] (translate [x 0 0] (sphere :radius r))))",
        "(union (translate [1 0 0] (sphere :radius 2)) (translate [3 0 0] (sphere :radius 4)))",
    );
    same(
        "(let [[x [y z]] [1 [2 3]]] (box :size [x y z]))",
        "(box :size [1 2 3])",
    );
    // A name from outside has its own value again after the loop.
    same(
        "(let [x 5] (union (for [[x y] [[1 2]]] (box :size [x y 1])) (sphere :radius x)))",
        "(union (box :size [1 2 1]) (sphere :radius 5))",
    );
    for (expr, why) in [
        ("(box :size (pick [1 2] 2))", "no item 2 in a list of 2"),
        ("(box :size (pick [1 2] -1))", "no item -1"),
        ("(box :size (pick [1 2] 0.5))", "no item 0.5"),
        ("(let [[x y] [1 2 3]] (box))", "3 items into 2 names"),
        ("(let [[x y] 3] (box))", "2 items to unpack"),
        ("(for [[] [[]]] (box))", "names to unpack"),
    ] {
        let err = body(expr).unwrap_err();
        assert!(
            err.contains(why) && err.starts_with("line 1:"),
            "{expr}: {err}"
        );
    }
}

/// The points of a curve as a list, without its arcs.
fn curve_points(curve: &str) -> Vec<[f32; 2]> {
    let points = curve_knots(&format!("(polyline (points-of {curve}))"));
    points.iter().map(|p| [p[0], p[1]]).collect()
}

/// The corners of a curve as an outline has them, with how each piece bends.
fn curve_knots(curve: &str) -> Vec<[f32; 3]> {
    let p =
        body(&format!("(extrude 1 (stroke {curve}))")).unwrap_or_else(|e| panic!("{curve}: {e}"));
    let made = steps(&p);
    let points = made.iter().filter(|op| op[0] == VERTEX);
    points.map(numbers).collect()
}

#[test]
fn outlines_keep_the_arcs_of_a_curve() {
    let close = |a: &[[f32; 3]], b: &[[f32; 3]]| {
        assert!(
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)),
            "{a:?}, not {b:?}"
        );
    };
    // An arc of a sixth of a turn, up and to the right, and its neighbours.
    let sixth = (std::f32::consts::PI / 12.0).tan();
    close(
        &curve_knots("(join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [0 4.7320508] :radius 2) (polyline [[0 4.7320508] [1 0]]))"),
        &[
            [-1., 0., 0.],
            [-1., 3., 0.],
            [0., 4.732_051, sixth],
            [1., 0., 0.],
        ],
    );
    close(
        &curve_knots("(arc [-1 0] [1 0] :radius -1)"),
        &[[-1., 0., 0.], [1., 0., -1.]],
    );
    // More than half a turn is two arcs.
    let eighth = (3.0 * std::f32::consts::PI / 16.0).tan();
    let far = 0.5f32.sqrt();
    close(
        &curve_knots("(arc [0 -1] [1 0] :through [-1 0])"),
        &[[0., -1., 0.], [-far, far, eighth], [1., 0., eighth]],
    );
    // A flat arc and a straight Bézier are lines.
    close(
        &curve_knots("(join (arc [0 0] [1 0] :radius 100000) (bezier [1 0] [2 0] [3 0]))"),
        &[[0., 0., 0.], [1., 0., 0.], [3., 0., 0.]],
    );
    // The arcs of a Bézier go on in each other's direction, start in its own
    // and are fewer than its lines.
    let curve = "(bezier [0 0] [1 3] [2 -3] [3 1])";
    let knots = curve_knots(curve);
    assert!(
        knots.len() * 3 < curve_points(curve).len() * 2,
        "{}",
        knots.len()
    );
    let mut before = 3f32.atan2(1.0);
    for ends in knots.windows(2) {
        let way = (ends[1][1] - ends[0][1]).atan2(ends[1][0] - ends[0][0]);
        let turn = 2.0 * ends[1][2].atan();
        assert!((way + turn - before).abs() < 2e-3, "{knots:?}");
        before = way - turn;
    }
    assert!((before - 4f32.atan2(1.0)).abs() < 2e-3);
    // The start of a closed outline is not there twice.
    let half = body("(extrude 1 (fill (join (arc [-1 0] [1 0] :radius 1) (polyline [[1 0] [-1 0]]))))")
        .unwrap();
    let corners: Vec<_> = steps(&half)
        .iter()
        .filter(|op| op[0] == VERTEX)
        .map(numbers)
        .collect();
    close(&corners, &[[-1., 0., 0.], [1., 0., 1.]]);
    // Turning back, with ends that repeat, or on one point.
    for odd in [
        "(bezier [0 0] [2 0] [1 0])",
        "(bezier [0 0] [0 0] [1 1] [1 1])",
        "(bezier [0 0] [2 2] [-1 2] [1 0])",
        "(bezier [0 0] [1 1] [0 0])",
    ] {
        let knots = curve_knots(&format!("(join {odd} (arc [5 5] [6 5] :radius 1))"));
        assert!(
            knots.iter().flatten().all(|x| x.is_finite()) && knots.len() < 60,
            "{odd}: {knots:?}"
        );
    }
}

#[test]
fn join_connects_curves_with_lines() {
    // A pointed arch: up, over the top in two arcs, and down.
    let arch = curve_points(
        "(join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [0 4.7320508] :radius 2) (arc [0 4.7320508] [1 3] :radius 2) (polyline [[1 3] [1 0]]))",
    );
    assert_eq!(arch.first(), Some(&[-1.0, 0.0]));
    assert_eq!(arch.last(), Some(&[1.0, 0.0]));
    assert!(arch.len() > 12 && arch.len() < 80, "{}", arch.len());
    for p in &arch {
        // The left arc is around [1 3] and the right one around [-1 3].
        let centre = if p[0] <= 0.0 { 1.0 } else { -1.0 };
        if p[1] > 3.0 {
            let r = (p[0] - centre).hypot(p[1] - 3.0);
            assert!((r - 2.0).abs() < 1e-4, "{p:?}");
        }
    }
    // A negative radius turns the other way, and :through finds its own.
    let left = curve_points("(arc [-1 0] [1 0] :radius -1)");
    let right = curve_points("(arc :tolerance 0.001 [-1 0] [1 0] :radius 1)");
    let through = curve_points("(arc :tolerance 0.001 [-1 0] [1 0] :through [0 1])");
    assert!(left
        .iter()
        .all(|p| p[1] <= 1e-6 && (p[0].hypot(p[1]) - 1.0).abs() < 1e-5));
    assert_eq!(right.len(), through.len());
    for (a, b) in right.iter().zip(&through) {
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5, "{a:?} {b:?}");
    }
    // More than half a turn.
    let most = curve_points("(arc [0 -1] [1 0] :through [-1 0])");
    assert!(most.iter().any(|p| p[1] > 0.99));
    // A Bézier stays within the tolerance: the middle of this one is known.
    let curve = curve_points("(bezier :tolerance 0.0001 [0 0] [1 2] [2 0])");
    for p in &curve {
        let t = p[0] / 2.0;
        assert!((p[1] - 4.0 * t * (1.0 - t)).abs() < 1e-5, "{p:?}");
    }
    let rough = curve_points("(bezier :tolerance 0.1 [0 0] [1 2] [2 0])");
    assert!(rough.len() < curve.len() / 4);
    assert_eq!(curve_points("(bezier [0 0] [1 0] [2 0] [3 0])").len(), 2);
    // Curves can come from a loop.
    assert_eq!(
        curve_points(
            "(join (for [i [0 1 2]] (polyline [[i (* i i)] [(+ i 1) (* (+ i 1) (+ i 1))]])))"
        ),
        [[0., 0.], [1., 1.], [2., 4.], [3., 9.]]
    );
    assert!(body("(sweep (arc [0 0 0] [2 0 0] :through [1 1 1]) (circle :radius 0.1))").is_ok());
    assert!(
        body("(extrude 1 (fill (join (polyline [[0 0] [1 0]]) (arc [1 0] [0 0] :radius -1))))").is_ok()
    );
    for (expr, why) in [
        ("(arc [0 0] [4 0] :radius 1)", "cannot reach"),
        ("(arc [0 0] [1 0])", "either :radius or :through"),
        ("(arc [1 0] :radius 1)", "missing argument end"),
        ("(arc [0 0] [0 0] :radius 1)", "two arcs"),
        ("(arc [0 0] [1 0] :through [2 0])", "not between"),
        ("(arc [0 0 0] [1 0 0] :radius 1)", "needs :through"),
        (
            "(arc [0 0] [1 0] :radius 5 :tolerance 1e-12)",
            "larger :tolerance",
        ),
        ("(bezier [0 0] [1 0])", "control points"),
        ("(polyline [[0 0] [1 0 0]])", "2 numbers"),
        ("(polyline [[1 1] [1 1]])", "2 different points"),
        ("(polyline [0 0])", "list of points"),
        ("(join [0 0] [1 0])", "use (polyline points)"),
        ("(join [[0 0] [1 0]])", "use (polyline points)"),
        (
            "(join (arc [0 0] [2 0] :radius 1) [2 -1])",
            "use (polyline points)",
        ),
        ("[[0 0] [1 0]]", "use (polyline points)"),
        ("(join)", "at least one"),
        ("(join 3)", "takes curves"),
        ("(join (circle))", "takes curves"),
        ("(polyline [[3]])", "list of points"),
    ] {
        let err = body(&format!("(extrude 1 (stroke {expr}))")).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn a_path_goes_smoothly_through_its_points() {
    // It goes through every point, also where they are unevenly spread, and
    // never strays far from them.
    let points = [[0., 0.], [1., 2.], [1.1, 2.1], [4., 0.], [5., 3.]];
    let curve = curve_points("(path [[0 0] [1 2] [1.1 2.1] [4 0] [5 3]])");
    for p in points {
        assert!(curve.iter().any(|q| q[..] == p), "{p:?} in {curve:?}");
    }
    assert!(curve
        .iter()
        .all(|p| p[0] > -0.5 && p[0] < 5.5 && p[1] > -0.5 && p[1] < 3.5));
    // Its arcs go on in each other's direction, all the way around when closed.
    let turns = |expr: &str| -> Vec<f32> {
        let knots = curve_knots(expr);
        let ways: Vec<_> = knots
            .windows(2)
            .map(|ends| {
                let way = (ends[1][1] - ends[0][1]).atan2(ends[1][0] - ends[0][0]);
                let turn = 2.0 * ends[1][2].atan();
                (way + turn, way - turn)
            })
            .collect();
        let next = ways.iter().skip(1).chain(&ways[..1]);
        ways.iter()
            .zip(next)
            .map(|(a, b)| ((a.1 - b.0) as f64).sin().abs() as f32)
            .collect()
    };
    let open = turns("(path [[0 0] [1 2] [1.1 2.1] [4 0] [5 3]])");
    assert!(open[..open.len() - 1].iter().all(|x| *x < 3e-3), "{open:?}");
    let closed = turns("(path [[1 0] [0 1] [-1 0] [0 -1] [1 0]])");
    assert!(closed.iter().all(|x| *x < 3e-3), "{closed:?}");
    // Points on a circle give the circle, closed or not and however spread.
    for on_circle in [
        "(path [[1 0] [0 1] [-1 0] [0 -1] [1 0]])",
        "(path [[1 0] [0.6 0.8] [-0.8 0.6] [-1 0]])",
        "(path [[1 0] [0 1] [-0.6 0.8]])",
    ] {
        for p in curve_points(on_circle) {
            let r = p.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((r - 1.0).abs() < 2e-3, "{on_circle}: {p:?}");
        }
    }
    // One that turns straight back stays finite.
    let back = curve_points("(path [[0 0] [1 0] [0 0] [0 1]])");
    assert!(back.iter().flatten().all(|x| x.is_finite()), "{back:?}");
    // Two points are a line, and so are three on one. Repeats add nothing.
    assert_eq!(curve_points("(path [[0 0] [2 2]])"), [[0., 0.], [2., 2.]]);
    assert!(curve_points("(path [[0 0] [1 1] [2 2]])").len() < 6);
    assert_eq!(
        curve_points("(path [[0 0] [0 0] [1 2] [1 2] [2 0]])"),
        curve_points("(path [[0 0] [1 2] [2 0]])")
    );
    // It works in 3D, and joined to others.
    assert!(body(
        "(wire (path [[0 0 0] [0 1 0.3] [0 2 0]]) \
         :radius [[0 0.2] [0.1 0.3] [0.8 0.1] [1 0.05]])"
    )
    .is_ok());
    assert!(
        body("(extrude 1 (fill (join (path [[0 0] [1 1] [2 0]]) (polyline [[2 0] [1 -1]]))))")
            .is_ok()
    );
    for (expr, why) in [
        ("(path [[1 1] [1 1]])", "2 different points"),
        ("(path [])", "list of points"),
        ("(path [0 0])", "list of points"),
        ("(path [[0 0] [1 0 0]])", "2 numbers"),
        ("(path [0 0] [1 1])", "list of points"),
    ] {
        let err = body(&format!("(extrude 1 (stroke {expr}))")).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn a_wire_is_the_balls_along_its_curve() {
    let spread = |i: usize, a: f32| ((i as f32 * a).sin() * 43758.547).fract() * 3.0;
    let samples: Vec<[f32; 3]> = (0..3000)
        .map(|i| [spread(i, 12.9898), spread(i, 78.233), spread(i, 37.719)])
        .collect();
    let measured = |body: &str| {
        let program = encode(&format!("(defn myshape [] {body})"));
        measure::distances(&program.unwrap_or_else(|e| panic!("{body}: {e}")), &samples)
    };
    let away = |p: &[f32; 3], q: [f32; 3]| {
        let d = [0, 1, 2].map(|i| p[i] - q[i]);
        d[0].hypot(d[1]).hypot(d[2])
    };
    // Never too far outside, and near the surface as good as exact. The
    // distance to a ball is a little too long, as only so many are tried.
    let same = |body: &str, ball: &dyn Fn(f32) -> ([f32; 3], f32)| {
        for (p, found) in samples.iter().zip(measured(body)) {
            let balls = (0..=4000).map(|i| {
                let (at, r) = ball(i as f32 / 4000.0);
                away(p, at) - r
            });
            let nearest = balls.fold(f32::MAX, f32::min);
            let off = nearest - found;
            assert!(
                off > -1e-4,
                "{body} at {p:?}: {found}, longer than {nearest}"
            );
            assert!(
                nearest.abs() > 0.3 || off < 2e-3,
                "{body} at {p:?}: {found}, not {nearest}"
            );
        }
    };
    let pi = std::f32::consts::PI;
    let half = |t: f32| [-(pi * t).cos(), (pi * t).sin(), 0.0];
    same(
        "(wire :radius 0.3 (arc [-1 0 0] [1 0 0] :through [0 1 0]))",
        &|t| (half(t), 0.3),
    );
    same("(wire :radius 0.5 (polyline [[0 -1 0] [0 1 0]]))", &|t| {
        ([0.0, 2.0 * t - 1.0, 0.0], 0.5)
    });
    same(
        "(wire :radius [[0 0.8] [1 0.1]] (polyline [[0 -1 0] [0 1 0]]))",
        &|t| ([0.0, 2.0 * t - 1.0, 0.0], 0.8 - 0.7 * t),
    );
    let swelling = wire::smooth(&[(0.0, 0.1), (0.4, 0.7), (1.0, 0.0)]);
    same(
        "(wire :radius [[0 0.1] [0.4 0.7] [1 0]] (arc [-1 0 0] [1 0 0] :through [0 1 0]))",
        &|t| (half(t), wire::radius(&swelling, t)),
    );
    // Three points on a parabola give that parabola.
    same(
        "(wire :radius [[0 0.2] [0.5 0.6] [1 0.2]] (arc [-1 0 0] [1 0 0] :through [0 1 0]))",
        &|t| (half(t), 0.2 + 1.6 * t * (1.0 - t)),
    );
    // More than half a turn, and all of one in two parts.
    let turn = |t: f32| {
        let (sin, cos) = (2.0 * pi * t).sin_cos();
        [cos, 0.0, sin]
    };
    same(
        "(wire :radius 0.2 (join (arc [1 0 0] [-1 0 0] :through [0 0 1]) (arc [-1 0 0] [1 0 0] :through [0 0 -1])))",
        &|t| (turn(t), 0.2),
    );
    // The arcs of a Bézier in space stay near it.
    let on = |t: f32| {
        let u = 1.0 - t;
        let [a, b, c, d] = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        [2.0 * (d - a), 2.0 * b - 2.0 * c, 2.0 * b + d]
    };
    same(
        "(wire :radius 0.3 (bezier :tolerance 0.0001 [-2 0 0] [0 2 2] [0 -2 0] [2 0 1]))",
        &|t| (on(t), 0.3),
    );
}

#[test]
fn a_smooth_radius_never_passes_its_points() {
    for points in [
        &[(0.0, 0.2), (0.3, 0.6), (0.6, 0.3), (1.0, 0.5)][..],
        &[(0.0, 0.1), (0.5, 0.1), (0.51, 0.9), (0.52, 0.2), (1.0, 0.2)],
        &[(0.0, 1.0), (0.01, 0.9), (0.9, 0.1), (1.0, 0.0)],
        &[(0.2, 0.1), (0.7, 0.4)],
        &[(0.0, 0.3), (0.98, 0.31), (1.0, 2.0)],
        &[(0.5, 0.7)],
    ] {
        let stops = wire::smooth(points);
        let at = |x: f32| wire::radius(&stops, x);
        for (x, r) in points {
            assert!((at(*x) - r).abs() < 1e-5, "{points:?} at {x}: {}", at(*x));
        }
        // Between two points it only goes from one to the other.
        for ends in points.windows(2) {
            let [(x, from), (to, end)] = [ends[0], ends[1]];
            let mut last = from;
            for i in 0..=200 {
                let r = at((x + (to - x) * i as f32 / 200.0).min(to));
                assert!((r - last) * (end - from) >= -1e-6, "{points:?} at {i}: {r}");
                last = r;
            }
        }
        // It has no kinks, on the way in and out of each point.
        let steep = |x: f32| (at(x + 1e-4) - at(x - 1e-4)) / 2e-4;
        for (x, _) in points.iter().filter(|(x, _)| (0.01..0.99).contains(x)) {
            let jump = (steep(x + 1e-4) - steep(x - 1e-4)).abs();
            let most = points
                .windows(2)
                .map(|p| (p[1].1 - p[0].1) / (p[1].0 - p[0].0));
            let most = most.fold(0.0f32, |most, x| most.max(x.abs()));
            assert!(jump <= 0.2 * most + 0.01, "{points:?} at {x}: {jump}");
        }
    }
    // Two points, or more in one line, change it evenly.
    let even = wire::smooth(&[(0.0, 1.0), (0.3, 0.7), (1.0, 0.0)]);
    for x in [0.1, 0.3, 0.5, 0.9] {
        assert!((wire::radius(&even, x) - 1.0 + x).abs() < 1e-5);
    }
}

#[test]
fn a_wire_takes_few_records_and_says_what_is_wrong() {
    let count = |body: &str| body_records(body);
    // A smooth curve and a smooth radius need no fine pieces.
    let leg = "(wire :radius [[0 0.1] [0.4 0.06] [0.6 0.07] [1 0.03]] \
               (path [[0 0 0] [0 -0.4 0.02] [0 -0.8 0]]))";
    assert!(count(leg) < 70, "{}", count(leg));
    assert_eq!(count("(wire :radius 0.1 (polyline [[0 0 0] [0 1 0]]))"), 4);
    // Its box holds it, turned or not.
    let program = encode(
        "(defn myshape [] (rotate [0 0 0.7] (wire :radius 0.2 (arc [-1 0 0] [1 0 0] :through [0 1 0]))))",
    );
    let half = program.unwrap().bound.unwrap().half;
    assert!(half[0] > 1.0 && half[0] < 1.35, "{half:?}");
    for (expr, why) in [
        ("(wire (polyline [[0 0 0] [0 1 0]]))", "needs :radius"),
        ("(wire :radius 0 (polyline [[0 0 0] [0 1 0]]))", "radius"),
        ("(wire :radius [[0 0]] (polyline [[0 0 0] [0 1 0]]))", "radius"),
        (
            "(wire :radius [[0 0.1] [1 -0.1]] (polyline [[0 0 0] [0 1 0]]))",
            "negative",
        ),
        (
            "(wire :radius [[0 0.1] [2 0.1]] (polyline [[0 0 0] [0 1 0]]))",
            "from 0 to 1",
        ),
        (
            "(wire :radius [[0.5 0.1] [0.2 0.1]] (polyline [[0 0 0] [0 1 0]]))",
            "go up",
        ),
        ("(wire :radius 0.1 (path [[0 0] [0 1]]))", "curve in 3D"),
        (
            "(wire :radius (path [[0 0.2] [0.4 0.9] [1 0.1]]) (polyline [[0 0 0] [0 1 0]]))",
            "a list of",
        ),
        (
            "(wire :radius 0.1 (polyline [[0 0 0] [0 0 0]]))",
            "different points",
        ),
        ("(wire :radius 0.1)", "missing argument curve"),
    ] {
        let err = body(expr).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
}

fn body_records(expr: &str) -> usize {
    body(expr).unwrap().ops.len()
}

#[test]
fn a_curve_is_not_a_list() {
    let arc = "(arc [0 0] [2 0] :radius 1.5)";
    for wrong in [
        format!("(count {arc})"),
        format!("(pick {arc} 0)"),
        format!("(for [p {arc}] p)"),
        "(let [[a b] (join (polyline [[0 0] [1 0]]))] a)".to_string(),
        format!("(reach [1 1] 1 {arc})"),
        format!("(interpolate {arc} 1)"),
        format!("(rotate 1 {arc})"),
        format!("(+ 1 {arc})"),
    ] {
        // Whatever the value would be, it is only looked at.
        let all = format!("(let [x {wrong}] (sphere))");
        assert!(body(&all).is_err(), "{wrong}");
    }
    // Nor is a list of points a curve.
    for (wrong, why) in [
        ("(extrude 1 (stroke [[0 0] [1 0] [1 1]]))", "polyline"),
        ("(extrude 1 (fill [[0 0] [1 0] [1 1]]))", "polyline"),
        ("(sweep [[0 0 0] [1 0 0]] (circle))", "polyline"),
        ("(wire :radius 1 [[0 0 0] [1 0 0]])", "polyline"),
        ("(populate :count 2 (sphere) [[0 0 0] [3 0 0]])", "polyline"),
        (
            "(extrude 1 (polygon (polyline [[0 0] [1 0] [1 1]])))",
            "use (fill curve)",
        ),
        (
            "(extrude 1 (fill (polyline [[0 0 0] [1 0 0] [1 1 0]])))",
            "in 2D",
        ),
    ] {
        let error = body(wrong).unwrap_err();
        assert!(error.contains(why), "{wrong}: {error}");
    }
    for right in [
        "(extrude 1 (stroke (polyline [[0 0] [1 0] [1 1]])))",
        "(sweep (polyline [[0 0 0] [1 0 0]]) (circle))",
        "(populate :count 2 (sphere) (polyline [[0 0 0] [3 0 0]]))",
        "(wire :radius [[0 1] [0.5 2] [1 1]] (arc [0 0 0] [9 0 0] :through [4 4 0]))",
    ] {
        assert!(body(right).is_ok(), "{right}");
    }
}

#[test]
fn join_fills_gaps_and_skips_them_where_curves_meet() {
    let same = |a: &str, b: &str| assert_eq!(curve_knots(a), curve_knots(b), "{a}");
    let arch = "(join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]]))";
    // A join is a curve too. Ends that meet need no line.
    same(
        "(join (join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1)) (polyline [[1 3] [1 0]]))",
        arch,
    );
    same(
        "(join [(polyline [[-1 0] [-1 3]]) [(arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]])]])",
        arch,
    );
    same("(join (arc [0 0] [2 0] :radius 1))", "(arc [0 0] [2 0] :radius 1)");
    // Between two curves that do not meet, a line.
    let two = curve_knots("(join (arc [0 0] [2 0] :radius 1) (arc [3 0] [5 0] :radius 1))");
    assert_eq!(two.len(), 4);
    assert_eq!(two[2], [3.0, 0.0, 0.0]);
    // Rounding keeps no two curves apart, wherever the join is.
    for at in ["0", "300"] {
        let near =
            format!("(join (arc [-1 {at}] [(sin pi) {at}] :radius 1) (arc [0 {at}] [1 {at}] :radius 1))");
        assert_eq!(curve_knots(&near).len(), 3, "{near}");
    }
    // But points stay as they are given.
    assert_eq!(
        curve_points("(join (polyline [[0 0] [1 0] [1.0000005 0] [2 0]]))").len(),
        4
    );
    // A part keeps its tolerance, unless the join has one.
    let count = |x: &str| curve_points(x).len();
    let fine = "(bezier :tolerance 0.0001 [0 0] [1 2] [2 0])";
    assert_eq!(count(&format!("(join {fine})")), count(fine));
    assert!(count(&format!("(join :tolerance 0.1 {fine})")) < count(fine) / 4);
}

#[test]
fn new_operations_have_boxes_and_errors() {
    for (expr, low, high) in [
        (
            "(elongate [2 0 1] (sphere :radius 1))",
            [-2., -1., -1.5],
            [2., 1., 1.5],
        ),
        (
            "(extrude 2 (elongate [2 0] (circle :radius 1)))",
            [-2., -1., -1.],
            [2., 1., 1.],
        ),
        // An arc goes past its corners, and turned as far as it reaches there.
        (
            "(extrude 2 (fill (arc [-1 0] [1 0] :radius 1)))",
            [-1., 0., -1.],
            [1., 1., 1.],
        ),
        (
            "(extrude 2 (rotate 1 (stroke :width 0.2 (arc [-1 0] [1 0] :radius 1))))",
            [-1.1, -0.941_471, -1.],
            [0.6403023, 1.1, 1.],
        ),
        // It narrows toward where it goes, whichever way that is.
        (
            "(extrude 4 :taper 0.5 (translate [2 0] (rectangle :size 2)))",
            [0.5, -1., -2.],
            [3., 1., 2.],
        ),
        (
            "(extrude 4 :taper 3 (rectangle :size 2))",
            [-3., -3., -2.],
            [3., 3., 2.],
        ),
        // So does a sweep, and copies along the same path with it.
        (
            "(sweep :taper 0.5 (polyline [[0 0 0] [0 0 8]]) (rectangle :size 2))",
            [-std::f32::consts::SQRT_2; 3],
            [std::f32::consts::SQRT_2, std::f32::consts::SQRT_2, 8.707_107],
        ),
        (
            "(populate :count 3 :taper 0.5 :radius 1 (box :size 1) (polyline [[0 0 0] [0 0 8]]))",
            [-0.5, 0.25, -0.5],
            [0.5, 1.5, 8.25],
        ),
        // A box from a point on a plane cuts along it.
        (
            "(intersection (box :size 4) (box :size 9 :from [0 0 1] :to [0 0 9]))",
            [-2., -2., 1.],
            [2., 2., 2.],
        ),
        (
            "(look-at [1 0 0] (box :size [1 2 3]))",
            [-1.5, -1., -0.5],
            [1.5, 1., 0.5],
        ),
        (
            "(look-at [0 1 0] (box :size [1 2 3]))",
            [-0.5, -1.5, -1.],
            [0.5, 1.5, 1.],
        ),
        (
            "(align [0 1 0] (box :size [4 2 4]) (translate [1 -7 0] (box :size 1)))",
            [0.5, 1., -0.5],
            [1.5, 2., 0.5],
        ),
        (
            "(align [-2 0 0] (sphere :radius 1) (box :size [2 1 1]))",
            [-3., -0.5, -0.5],
            [-1., 0.5, 0.5],
        ),
        (
            "(populate :count 5 (box :size 1) (polyline [[0 0 0] [0 0 8]]))",
            [-0.5, -0.5, -0.5],
            [0.5, 0.5, 8.5],
        ),
    ] {
        let p = body(expr).unwrap_or_else(|e| panic!("{expr}: {e}"));
        assert!(
            near(p.span[0], low) && near(p.span[1], high),
            "{expr}: {:?}",
            p.span
        );
    }
    for (expr, why) in [
        ("(elongate [1 -1 0] (box))", "negative"),
        ("(elongate [1 0] (box))", "3 vector components"),
        ("(extrude 1 :taper -1 (circle))", "negative"),
        ("(extrude 1 (look-at [1 0 0] (circle)))", "needs a solid"),
        ("(align [1 1 0] (box) (box))", "one axis"),
        ("(align [0 0 0] (box) (box))", "one axis"),
        (
            "(extrude 1 (align [1 0 0] (circle) (circle)))",
            "two solids",
        ),
        ("(align [1 0 0] (box))", "missing argument shape"),
        (
            "(populate (box) (polyline [[0 0 0] [1 0 0]]))",
            "either :count or :spacing",
        ),
        (
            "(populate :count 0 (box) (polyline [[0 0 0] [1 0 0]]))",
            "count from 1",
        ),
        (
            "(populate :count 2 (box) (polyline [[0 0] [1 0]]))",
            "curve in 3D",
        ),
    ] {
        let err = body(expr).unwrap_err();
        assert!(err.contains(why), "{expr}: {err}");
    }
    // What changes nothing costs nothing.
    let plain = body("(box)").unwrap().ops;
    for expr in ["(elongate [0 0 0] (box))", "(look-at [0 0 -1] (box))"] {
        assert_eq!(body(expr).unwrap().ops, plain, "{expr}");
    }
}

#[test]
fn populate_stands_copies_along_a_path() {
    let moves = |expr: &str| {
        let ops = steps(&body(expr).unwrap_or_else(|e| panic!("{expr}: {e}")));
        let moves = ops.iter().filter(|op| op[0] == TRANSLATE);
        moves.map(numbers).collect::<Vec<_>>()
    };
    // Both ends of an open path, and once around a closed one.
    let open = "(sphere :radius 1) (polyline [[0 0 0] [4 0 0] [4 0 4]])";
    assert_eq!(
        moves(&format!("(populate :count 3 {open})")),
        [[4., 0., 0.], [4., 0., 4.]]
    );
    assert_eq!(moves(&format!("(populate :spacing 1.9 {open})")).len(), 4);
    let closed = moves(
        "(populate :count 4 (sphere :radius 1) (polyline [[1 0 1] [5 0 1] [5 0 5] [1 0 5] [1 0 1]]))",
    );
    assert_eq!(
        closed,
        [[1., 0., 1.], [5., 0., 1.], [5., 0., 5.], [1., 0., 5.]]
    );
    // A straight row that leaves room is an array.
    let row = |r: f32| {
        let p = body(&format!(
            "(populate :count 50 (sphere :radius {r}) (polyline [[0 0 0] [49 0 0]]))"
        ));
        count(&p.unwrap(), SPHERE)
    };
    assert_eq!((row(0.4), row(0.6)), (2, 50));
}

#[test]
fn scatter_spreads_copies_evenly_over_a_surface() {
    let folder = std::env::temp_dir().join(format!("slime-scatter-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    crate::png::write(&folder.join("leaf.png"), 1, 1, &[9; 3]).unwrap();
    let build = |options: &str, on: &str| {
        let body = format!("(scatter {options} (card \"leaf.png\") {on})");
        encode_with(
            &format!("(defn myshape [] {body})"),
            "myshape",
            &[],
            &folder,
        )
    };
    let cards = |options: &str, on: &str| {
        build(options, on)
            .unwrap_or_else(|e| panic!("{options} {on}: {e}"))
            .cards
    };
    let share = |cards: &[Card], is: &dyn Fn(&Card) -> bool| {
        cards.iter().filter(|c| is(c)).count() as f32 / cards.len() as f32
    };

    // On a sphere, a slab of equal height has an equal area.
    let ball = cards(":count 8000", "(translate [5 0 0] (sphere :radius 2))");
    assert_eq!(ball.len(), 8000);
    for c in &ball {
        let out = [c.at[0] - 5.0, c.at[1], c.at[2]].map(|x| x / 2.0);
        assert!((curve::dot(out, out) - 1.0).abs() < 1e-3, "{c:?}");
        assert!(curve::dot(out, c.up) > 0.999, "{c:?}");
    }
    assert!((share(&ball, &|c| c.at[1] > 1.0) - 0.25).abs() < 0.02);
    assert!((share(&ball, &|c| c.at[0] > 6.0) - 0.25).abs() < 0.02);
    // Every way of turning around the normal is as likely.
    assert!((share(&ball, &|c| c.across[1] > 0.0) - 0.5).abs() < 0.03);

    // The top of a 4 x 1 x 2 box has 8 of its 28.
    let slab = "(box :size [4 1 2])";
    let all = cards(":count 8000", slab);
    assert!((share(&all, &|c| c.up[1] > 0.9) - 8.0 / 28.0).abs() < 0.02);
    // Nothing on what another solid hides, or in a cut that is not there.
    let half = "(union (box :size 2) (translate [1 0 0] (box :size [2 2 2])))";
    assert_eq!(
        share(&cards(":count 4000", half), &|c| c.at[0].abs() < 0.9
            && c.at[1].abs() < 0.9
            && c.at[2].abs() < 0.9),
        0.0
    );

    let top = cards(":count 500 :steepest 0.3", slab);
    assert!(top.iter().all(|c| (c.at[1] - 0.5).abs() < 1e-3));
    let upright = cards(":count 500 :up [0 1 0]", "(sphere :radius 2)");
    assert!(upright.iter().all(|c| c.up[1] > 0.999));
    assert_eq!(cards(":count 50", slab), cards(":count 50", slab));
    assert_ne!(cards(":count 50 :seed 1", slab), cards(":count 50", slab));

    for (options, on, why) in [
        ("", slab, "needs a :count"),
        (":count 0", slab, "from 1 to"),
        (":count 9", "(circle)", "needs a solid"),
        (":count 9", "(card \"leaf.png\")", "a card is flat"),
        (
            ":count 9 :up [0 -1 0] :steepest 0.1",
            "(cone :radius 1 :top 0 :from [0 1 0] :to [0 0 0])",
            "found only",
        ),
    ] {
        let e = build(options, on).unwrap_err();
        assert!(e.contains(why), "{options} {on}: {e}");
    }
    let solids = encode("(defn myshape [] (scatter :count 5000 (sphere :radius 0.1) (box)))");
    assert!(solids.unwrap_err().contains("from 1 to 4096"));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn saved_parameters_are_the_new_defaults_and_nothing_else_changes() {
    let source = "\u{feff}; (defn myshape [[r :default 9]] é)\r\n(defn other [[r :default 7]] (sphere :radius r))\r\n\
        (defn myshape [[r :default 0.5] ; not [r :default 1]\r\n  [name :default \"a ] \\\" b\"] [size :default [1 (+ 1 1) 3]],\r\n  \
        [wide :default (* 2 (+ 1 1))] [far :default 3]]\r\n  (union (other :r r) (translate [far 0 0] (box :size wide))))\r\n";
    let mut program = encode(source).unwrap();
    assert_eq!(program.with_defaults(source).unwrap(), source);
    for (name, value) in [("r", 0.25), ("wide", -1.5), ("far", 12.0)] {
        let p = program.params.iter_mut().find(|p| p.name == name);
        p.unwrap().value = value;
    }
    // A box cannot be that wide, but this does not build it.
    let saved = program.with_defaults(source).unwrap();
    let expected = source
        .replace("[r :default 0.5]", "[r :default 0.25]")
        .replace("[wide :default (* 2 (+ 1 1))]", "[wide :default -1.5]")
        .replace("[far :default 3]", "[far :default 12]");
    assert_eq!(saved, expected);
    assert!(!program.settle("(box)", saved.clone()));
    assert!(program.settle(source, saved.clone()));
    assert!(program.params.iter().all(|p| p.value == p.default));
    assert_eq!(program.with_defaults(&saved).unwrap(), saved);

    program.params[0].value = 1.0;
    let error = program
        .with_defaults("(defn myshape [] (box))")
        .unwrap_err();
    assert!(error.contains("no default for r"), "{error}");
}

#[test]
fn scattered_copies_are_next_to_their_neighbours_in_the_program() {
    let scatter = "(scatter :count 400 (sphere :radius 0.1) (box :size [20 0.1 20]))";
    let program = encode(&format!("(defn myshape [] {scatter})")).unwrap();
    let made = steps(&program);
    let moves = made.iter().filter(|op| op[0] == TRANSLATE);
    let at: Vec<_> = moves
        .map(|op| [1, 2, 3].map(|i| f32::from_bits(op[i])))
        .collect();
    assert_eq!(at.len(), 400);
    let far = |pair: &[[f32; 3]]| {
        let way = [0, 1, 2].map(|i| pair[1][i] - pair[0][i]);
        curve::dot(way, way).sqrt()
    };
    // Two random places on this square are about 10 apart.
    let apart = at.windows(2).map(far).sum::<f32>() / 399.0;
    assert!(apart < 2.5, "{apart}");
}

#[test]
fn places_are_found_once_for_the_same_ground() {
    let ball = |r: f32| Node::new(3, r, Kind::Leaf(instruction(SPHERE, &[r]))).unwrap();
    let find = |r: f32, seed: f32| {
        measure::places(&ball(r), &[], 40, seed, [0.0, 1.0, 0.0], None).unwrap()
    };
    let first = find(1.25, 7.0);
    assert!(Arc::ptr_eq(&first, &find(1.25, 7.0)));
    assert!(!Arc::ptr_eq(&first, &find(1.25, 8.0)));
    assert!(!Arc::ptr_eq(&first, &find(1.26, 7.0)));
}

#[test]
fn cards_leave_the_records_and_stand_where_they_are_placed() {
    let folder = std::env::temp_dir().join(format!("slime-cards-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    crate::png::write(&folder.join("leaf.png"), 1, 2, &[9; 6]).unwrap();
    let build = |expr: &str| {
        let source = format!("(defn myshape [] {expr})");
        encode_bare(&source, "myshape", &folder)
    };
    let cards = |expr: &str| build(expr).unwrap_or_else(|e| panic!("{expr}: {e}")).cards;
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);

    // The image is half as wide as high, and the card stands on its origin.
    let one = cards("(translate [1 2 3] (scale 2 (card \"leaf.png\" :size 0.5)))")[0];
    assert!(near(one.at, [1.0, 2.0, 3.0]));
    assert!(near(one.across, [0.25, 0.0, 0.0]) && near(one.up, [0.0, 1.0, 0.0]));

    // The solid beside a card is what it would be without it.
    let leaf = "(card \"leaf.png\")";
    for (around, count) in [
        ("(array :count 5 :axis [2 0 0] X)", 5),
        ("(ring 6 (translate [3 0 0] X))", 6),
        ("(mirror [1 0 0] (translate [3 0 0] X))", 2),
        ("(populate :count 4 X (polyline [[0 0 0] [9 0 0]]))", 4),
        ("(paint (material) X)", 1),
    ] {
        let of = |inside: &str| build(&around.replace('X', inside)).unwrap();
        let both = of(&format!("(union (sphere :radius 0.5) {leaf})"));
        assert_eq!(both.cards.len(), count, "{around}");
        assert_eq!(both.ops, of("(sphere :radius 0.5)").ops, "{around}");
        assert_eq!(of(leaf).cards.len(), count, "{around}");
    }
    let image = cards(&format!("(mirror [1 0 0] (translate [3 0 0] {leaf}))"))[1];
    assert!(near(image.at, [-3.0, 0.0, 0.0]) && image.across[0] < 0.0);

    // Around a path along x, y goes toward z.
    let turned = cards(&format!(
        "(populate :count 2 :turn (/ pi 2) :radius 0.5 {leaf} (polyline [[0 0 0] [4 0 0]]))"
    ));
    assert!(near(turned[0].at, [0.0, 0.5, 0.0]) && near(turned[0].up, [0.0, 1.0, 0.0]));
    assert!(near(turned[1].at, [4.0, 0.0, 0.5]) && near(turned[1].up, [0.0, 0.0, 1.0]));
    let spread =
        format!("(populate :count 50 :turn-spread 0.3 {leaf} (polyline [[0 0 0] [4 0 0]]))");
    let off: Vec<f32> = cards(&spread).iter().map(|c| c.up[2].asin()).collect();
    assert!(off.iter().all(|x| x.abs() <= 0.3001) && off.iter().any(|x| x.abs() > 0.2));
    assert_eq!(cards(&spread), cards(&spread));

    for (bad, why) in [
        ("(difference (box) X)", "difference needs solids"),
        ("(union :smooth 0.1 (box) X)", "a smooth union needs solids"),
        (
            "(difference :smooth 0.1 (box) X)",
            "difference needs solids",
        ),
        ("(shell 0.1 X)", "shell needs solids"),
        ("(card 3)", "path of a PNG"),
        ("(card \"leaf.png\" :size 0)", "size must be positive"),
        (
            "(populate :count 2 :turn-spread -1 X (polyline [[0 0 0] [1 0 0]]))",
            "cannot be negative",
        ),
    ] {
        let e = build(&bad.replace('X', leaf)).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_repeated_call_gives_what_it_gave_before() {
    let functions = "(def red (material :color [1 0 0]))
        (def blue (material :color [0 0 1]))
        (defn ball [m [r :default 1]] (paint m (sphere :radius r)))
        (defn pair [s x] (union s (translate [x 0 0] s)))";
    let of = |body: &str| encode(&format!("{functions} (defn myshape [] {body})")).unwrap();
    // Each argument tells calls apart: a number, a material and a shape.
    let called = of("(union (ball red) (ball blue) (ball red) (ball red :r 2) \
        (pair (ball blue) 3) (pair (ball red) 3) (pair (ball red) 4) (pair (ball red) 4))");
    let ball = |m: &str, r: u32| format!("(paint {m} (sphere :radius {r}))");
    let pair = |m: &str, x: u32| format!("(union {0} (translate [{x} 0 0] {0}))", ball(m, 1));
    let written = of(&format!(
        "(union {} {} {} {} {} {} {} {})",
        ball("red", 1),
        ball("blue", 1),
        ball("red", 1),
        ball("red", 2),
        pair("blue", 3),
        pair("red", 3),
        pair("red", 4),
        pair("red", 4)
    ));
    assert_eq!(called.ops, written.ops);
    assert_eq!(called.materials, written.materials);

    // Repeating is quick, but what it makes still counts: 2^40 spheres.
    let mut doubling = String::from("(defn f0 [] (sphere))");
    for i in 1..=40 {
        doubling += &format!("(defn f{i} [] (union (f{0}) (f{0})))", i - 1);
    }
    let error = encode(&format!("{doubling} (defn myshape [] (f40))")).unwrap_err();
    assert!(error.contains("expansion limit"), "{error}");
}

/// Checks the numbers that an expression comes to, as the sizes of boxes.
fn same_boxes(definitions: &str, expression: &str, expected: &str) {
    let of = |list: &str| {
        let source = format!(
            "{definitions} (defn myshape [] (union (for [n {list}] (box :size [1 1 n]))))"
        );
        encode(&source).unwrap_or_else(|err| panic!("{expression}: {err}"))
    };
    assert_eq!(of(expression).ops, of(expected).ops, "{expression}");
}

#[test]
fn functions_without_a_name_are_values() {
    let file = "(def k 10) (def triple (fn [x] (* x 3)))
        (def down (fn [n] (if (< n 1) 7 (down (- n 1)))))
        (defn each [f list] (for [x list] (f x)))
        (defn adder [n] (fn [x] (+ x n)))
        (defn wheel [x] (* x 100))";
    for (expression, expected) in [
        ("(let [mysquare (fn [x] (* x x))] [(mysquare 3) (mysquare 4)])", "[9 16]"),
        ("[((fn [x] (* x x)) 3) ((fn [] 5)) ((pick [triple (fn [x] x)] 1) 4)]", "[9 5 4]"),
        ("[(triple 2) (down 3)]", "[6 7]"),
        ("(each (fn [x] (* x k)) [1 2])", "[10 20]"),
        // It keeps the names from where it was made, not from where it is
        // called, and later ones do not change them.
        ("(let [n 1 f (fn [x] (+ x n)) n 50] [(f 1) n])", "[2 50]"),
        ("(let [x 5 list 9] (each (fn [y] (+ x y list)) [1 2]))", "[15 16]"),
        ("[((adder 1) 1) ((adder 2) 1) ((adder 1) 2)]", "[2 3 3]"),
        ("(for [f (for [i [1 2 3]] (fn [x] (* i x)))] (f 10))", "[10 20 30]"),
        ("(let [a (fn [x] (+ x 1)) b (fn [x] (* 2 (a x)))] [(b 1) (b 2)])", "[4 6]"),
        ("(let [f (fn [a [b :default (* a 2)]] (+ a b))] [(f 1) (f 1 :b 5) (f :a 2)])", "[3 6 6]"),
        // A local function hides one of the file. A number does not.
        ("(let [wheel (fn [x] x)] [(wheel 3)])", "[3]"),
        ("(let [wheel (wheel 1)] [(wheel 2) wheel])", "[200 100]"),
        // A parameter hides a name from outside.
        ("(let [x 1 f (fn [x] (+ x 1))] [(f 5) (f x)])", "[6 2]"),
    ] {
        same_boxes(file, expression, expected);
    }
    for (body, expected) in [
        ("(let [f (fn [x] x)] (f))", "missing x in call to f"),
        ("(let [f (fn [x] x)] (f 1 2))", "argument"),
        ("(let [scale (fn [x] x)] (scale 1))", "scale is built in"),
        ("((fn [offset] (offset 1)) (fn [x] x))", "offset is built in"),
        ("(fn [x x] x)", "duplicate parameter x"),
        ("(fn x x)", "expected [...]"),
        ("(fn [x])", "expected (fn [params] body)"),
        ("((+ 1 2) 3)", "cannot call a number"),
        ("(+ 1 (fn [x] x))", "got a function"),
        ("(let [f (fn [x] (f x))] (f 1))", "unknown function 'f'"),
        ("(if (= triple triple) 1 2)", "cannot compare a function"),
    ] {
        let err = encode(&format!("{file} (defn myshape [] {body})")).err();
        let err = err.unwrap_or_else(|| panic!("{body} is no error"));
        assert!(err.contains(expected), "{body}: {err}");
    }
    let err = encode("(def scale (fn [x] x)) (defn myshape [] (box))").unwrap_err();
    assert!(err.contains("scale is built in"), "{err}");
}

#[test]
fn displace_reads_its_image_where_the_shape_is_sampled() {
    let folder = std::env::temp_dir().join(format!("slime-encode-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["a.png", "b.png"] {
        std::fs::write(folder.join(name), crate::png::bytes(1, 1, &[255; 3])).unwrap();
    }
    let of = |body: &str| {
        let source = format!("(defn myshape [] {body})");
        encode_bare(&source, "myshape", &folder)
    };
    let ground = "(translate [0 -1 0] (box :size [8 2 8]))";
    let hill = format!("(displace \"a.png\" :height 3 :scale 8 {ground})");

    let program = of(&hill).unwrap();
    // The box is moved by itself, so the sample is still where it was.
    assert_eq!(program.ops[0][0], BOX | 1 << 22);
    assert_eq!(
        program.ops[2],
        [DISPLACE | 1 << 18, 0, 3f32.to_bits(), 8f32.to_bits()]
    );
    // The box grows by the height.
    assert_eq!(program.span, [[-7.0, -5.0, -7.0], [7.0, 3.0, 7.0]]);

    // Each image is there once, whatever uses it.
    let program = of(&format!(
        "(union {hill} (displace \"b.png\" (box)) (translate [30 0 0] {hill}))"
    ));
    assert_eq!(program.unwrap().heights.len(), 2);

    // A blend and an offset get a raw distance, made safe once at the end.
    let program = of(&format!(
        "(scale 2 (offset 0.1 (union :smooth 1 {hill} (sphere))))"
    ));
    let program = program.unwrap();
    let made = steps(&program);
    let displace = made.iter().find(|op| op[0] == DISPLACE).unwrap();
    assert_eq!(displace[1], RAW);
    let calms: Vec<_> = made.iter().filter(|op| op[0] == CALM).collect();
    assert_eq!(calms, [&instruction(CALM, &[3.0, 1.0])]);

    for (body, why) in [
        ("(displace \"none.png\" (box))", "none.png"),
        ("(displace \"a.png\" (circle))", "solid"),
        ("(displace 3 (box))", "path of a PNG"),
        (
            "(displace \"a.png\" :height 0 (box))",
            "height must be positive",
        ),
        (
            "(displace \"a.png\" :scale -1 (box))",
            "scale must be positive",
        ),
    ] {
        let error = of(body).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

fn boxes_of(source: &str, names: &str) -> Result<Vec<String>> {
    let text = super::boxes(source, "myshape", &[], Path::new(""), names)?;
    // One space between columns.
    let line = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(text.lines().map(line).collect())
}

#[test]
fn boxes_tell_equal_calls_apart() {
    let source = "(defn lamp [] (box :size 2))
        (defn at [x s] (translate [x 0 0] s))
        (defn bakery [] (union (lamp)
          (at 10 (lamp))))
        (defn myshape [] (union (bakery) (translate [0 20 0] (rotate [0 0 (/ pi 2)] (bakery)))))";
    let all = [
        "part line x y z",
        "myshape 5 -1 to 11 -1 to 31 -1 to 1",
        "bakery#1 5 -1 to 11 -1 to 1 -1 to 1",
        "bakery#1/lamp#1 3 -1 to 1 -1 to 1 -1 to 1",
        "bakery#1/lamp#2 4 9 to 11 -1 to 1 -1 to 1",
        "bakery#2 5 -1 to 1 19 to 31 -1 to 1",
        "bakery#2/lamp#1 3 -1 to 1 19 to 21 -1 to 1",
        "bakery#2/lamp#2 4 -1 to 1 29 to 31 -1 to 1",
    ];
    assert_eq!(boxes_of(source, "").unwrap(), all);
    // Seen from the bakery, there is one, where it was built.
    let text = super::boxes(source, "bakery", &[], Path::new(""), "lamp").unwrap();
    let last = text.lines().last().unwrap();
    assert_eq!(last.split_whitespace().last(), Some("8"), "{text}");
    // A function that is given a shape is a part when it is asked for.
    assert_eq!(
        boxes_of(source, "at").unwrap()[1],
        "at#1 4 9 to 11 -1 to 1 -1 to 1"
    );
    // Only lamps in a bakery, whose own box is not asked for.
    assert_eq!(boxes_of(source, "bakery/lamp").unwrap()[1], all[3]);
}

#[test]
fn boxes_say_how_parts_lie() {
    let source = "(defn a [] (box :size 2))
        (defn b [] (translate [1.5 0 0] (box :size 2)))
        (defn c [] (translate [-2 0 0] (box :size 2)))
        (defn d [] (translate [4 5 0] (box :size 2)))
        (defn hole [] (sphere :radius 0.5))
        (defn unused [] (box))
        (defn flat [] (circle))
        (defn myshape [] (union (difference (a) (hole)) (b) (c) (d) (extrude 1 (flat))))";
    let found = boxes_of(source, "a,b,c,d").unwrap();
    assert_eq!(
        found[5..],
        [
            "",
            "a b overlap 0.5 x 2 x 2",
            "a c touch",
            "a d apart 3.606",
            "b c apart 1.5",
            "b d apart 3.041",
            "c d apart 5",
        ]
    );
    let hole = "hole 8 -0.5 to 0.5 -0.5 to 0.5 -0.5 to 0.5 cuts";
    assert_eq!(boxes_of(source, "hole").unwrap()[1], hole);
    for (names, why) in [
        ("oven", "no function oven"),
        ("unused", "no part unused"),
        ("flat", "no part flat"),
        ("a/b", "no part a/b"),
        ("a,,b", "missing"),
    ] {
        let error = boxes_of(source, names).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn boxes_hold_lists_loops_and_copies() {
    let body = |body: &str| {
        let source = format!(
            "(defn post [] (box :size 1))
            (defn pair [] [(post) (translate [4 0 0] (post))])
            (defn myshape [] {body})"
        );
        move |names: &str| boxes_of(&source, names).unwrap()[1..].to_vec()
    };
    // A list is one part, also when there are two of it.
    let lists = body("(union (pair) (translate [0 9 0] (pair)))");
    let pairs = lists("pair");
    assert_eq!(pairs[0], "pair#1 3 -0.5 to 4.5 -0.5 to 0.5 -0.5 to 0.5");
    assert_eq!(pairs[1], "pair#2 3 -0.5 to 4.5 8.5 to 9.5 -0.5 to 0.5");
    let loops = body("(for [i (range 3)] (translate [(* 2 i) 0 0] (post)))");
    assert_eq!(
        loops("post")[2],
        "post#3 3 3.5 to 4.5 -0.5 to 0.5 -0.5 to 0.5"
    );
    let array = body("(translate [1 0 0] (array :count 5 :axis [2 0 0] (post)))");
    let row = "post 3 0.5 to 9.5 -0.5 to 0.5 -0.5 to 0.5 5 copies";
    assert_eq!(array("post"), [row]);
    let ring = body("(ring 4 (translate [3 0 0] (post)))");
    let round = "post 3 -3.5 to 3.5 -0.5 to 0.5 -3.5 to 3.5 4 copies";
    assert_eq!(ring("post"), [round]);
    let mirror = body("(mirror [1 0 0] (translate [3 0 0] (post)))");
    assert_eq!(
        mirror("post")[1],
        "post#2 3 -3.5 to -2.5 -0.5 to 0.5 -0.5 to 0.5"
    );
    let long = body("(elongate [2 0 0] (post))");
    let [min, max] = encode("(defn myshape [] (elongate [2 0 0] (box :size 1)))")
        .unwrap()
        .span;
    let x = format!("post 3 {} to {} ", min[0], max[0]);
    assert!(long("post")[0].starts_with(&x), "{:?} {x}", long("post"));
}

#[test]
fn tags_do_not_change_the_program() {
    let source = "(defn post [] (cylinder :radius 0.2 :height 2))
        (defn fence [n] (for [i (range n)] (translate [i 0 0] (post))))
        (defn myshape [] (union (fence 20) (rotate [0 1 0] (fence 20)) (ring 6 (translate [30 0 0] (post)))))";
    let all = boxes::Wanted::new("").unwrap();
    let build = |wanted| {
        let mut memory = Memory::new(source, Path::new("")).unwrap();
        let model = eval::construct(&mut memory, "myshape", &[], wanted).unwrap();
        (model.0.tagged, model.0.program().unwrap())
    };
    let (plain, tagged) = (build(None), build(Some(&all)));
    assert_eq!((plain.0, tagged.0), (false, true));
    assert_eq!(plain.1, tagged.1);
}

/// The records without their material numbers, and those materials.
fn painted(p: &Program) -> (Vec<Instruction>, Vec<Material>) {
    let (mut ops, mut materials) = (p.ops.to_vec(), Vec::new());
    for (at, op) in instructions(&p.ops) {
        if let Some(slot) = Word(op[0]).material() {
            ops[at][0] &= !(0xfff << 6);
            materials.push(p.materials[slot as usize].clone());
        }
    }
    (ops, materials)
}

/// The records of the last shape without copying any.
fn written_anew() -> Vec<Instruction> {
    MEMORY.with_borrow(|m| {
        let (_, shape) = m.as_ref().unwrap().shape.as_ref().unwrap();
        shape.program().unwrap()
    })
}

/// The examples paint what they show. The sources in these tests do not.
fn is_bare(entry: &str) -> bool {
    entry == "myshape"
}

/// Goes over to this source, and compares with a program built from nothing.
/// Returns the work that was left to do and all there is, or the error.
fn edited(source: &str, entry: &str, folder: &Path) -> Result<[usize; 2]> {
    let encode = || encode_as(source, entry, &[], folder, is_bare(entry));
    let quick = encode();
    // On another thread, so that the memory of this one stays.
    let (anew, all) = std::thread::scope(|threads| {
        let build = || (encode(), last_work());
        threads.spawn(build).join().unwrap()
    });
    let (quick, anew) = match (quick, anew) {
        (Ok(quick), Ok(anew)) => (quick, anew),
        (quick, anew) => {
            assert_eq!(quick.as_ref().err(), anew.as_ref().err());
            return Err(anew.err().unwrap());
        }
    };
    assert!(*quick.ops == written_anew());
    assert!(painted(&quick) == painted(&anew), "{source}");
    assert_eq!(quick.span, anew.span);
    assert_eq!(quick.missing, anew.missing);
    assert_eq!(quick.params.len(), anew.params.len());
    let cards = |p: &Program| {
        let card = |c: &cards::Card| {
            let image = &p.card_images[c.image as usize];
            (c.at, c.across, c.up, image.width, image.height)
        };
        p.cards.iter().map(card).collect::<Vec<_>>()
    };
    assert_eq!(cards(&quick), cards(&anew));
    Ok([last_work(), all])
}
fn last_work() -> usize {
    MEMORY.with_borrow(|m| m.as_ref().map_or(0, |m| m.made.last().unwrap().1))
}

#[test]
fn an_edit_reaches_functions_without_a_name() {
    let source = "(def size 0.4)
        (defn ball [r] (sphere :radius (* r size)))
        (def make (fn [r] (ball r)))
        (defn maker [r] (fn [x] (translate [x r 0] (make r))))
        (defn row [f n] (union (for [i (range n)] (f i))))
        (defn walls [n] (row (fn [i] (translate [i 9 0] (box))) n))
        (defn myshape [[a :default 1]]
            (union (walls 3000) (row (maker 1) 3)
                (row (fn [i] (translate [i a 5] (ball 1))) 4)))";
    let here = Path::new("");
    let go = |source: &str| edited(source, "myshape", here).unwrap();
    go(source);
    for (from, to) in [
        // What a function uses, though the one that calls it stays.
        ("size 0.4", "size 0.5"),
        ("(sphere :radius (* r size))", "(box :size (* r size))"),
        ("[i a 5]", "[i a 6]"),
        ("[x r 0]", "[x r 1]"),
        ("(fn [r] (ball r))", "(fn [r] (ball (* 2 r)))"),
        ("(row (maker 1) 3)", "(row (maker 2) 3)"),
        ("(def make", "; a note\n (def make"),
        (":default 1", ":default 2"),
    ] {
        for source in [source.replace(from, to), source.to_owned()] {
            let [work, all] = go(&source);
            assert!(work * 20 < all, "{from}: {work} of {all}");
        }
    }
}

#[test]
fn an_edit_only_makes_what_it_reaches() {
    let source = "(def red (material :color [1 0 0]))
        (def size 0.4)
        (defn ball [m] (paint m (sphere :radius size)))
        (defn wall [n] (for [i (range n)] (translate [i 0 0] (box))))
        (defn walls [] (union (wall 3000) (translate [0 0 5] (wall 3001))))
        (defn odd [n] (if (< n 1) (box) (even (- n 1))))
        (defn even [n] (if (< n 1) (sphere) (odd (- n 1))))
        (defn myshape [[a :default 1]] (union (walls) (translate [0 a 0] (ball red))
            (translate [0 9 0] (odd 3)) (translate [0 5 0] (card \"no.png\"))))";
    let here = Path::new("");
    let go = |source: &str| edited(source, "myshape", here);
    go(source).unwrap();
    let quick = |source: &str| {
        let [work, all] = go(source).unwrap();
        assert!(work * 50 < all, "{work} of {all}");
    };
    // Lines and comments, a color, a value, a sub-shape's argument, one of
    // two functions that call each other, a new function and one less.
    quick(&format!(
        "; hello\n\n{}",
        source.replace("(def size", "; there\n (def size")
    ));
    quick(&source.replace("[1 0 0]))", "[0 1 0]))"));
    quick(&source.replace("size 0.4", "size 0.5"));
    quick(&source.replace("(odd 3)", "(odd 2)"));
    quick(&source.replace("(< n 1) (sphere)", "(< n 1) (torus)"));
    quick(
        &source
            .replace("(ball red)", "(more red)")
            .replace("(defn odd", "(defn more [m] (ball m)) (defn odd"),
    );
    quick(&source.replace("no.png", "gone.png"));
    quick(&source.replace("(card \"no.png\")", "(box)"));
    quick(source);
    // What is far down reaches up through all that uses it.
    let [work, all] = go(&source.replace("0 0] (box)", "0 0] (sphere)")).unwrap();
    assert!(work * 10 > all * 9, "{work} of {all}");
    go(source).unwrap();
    // Errors are those of the whole file, also where nothing has changed, and
    // the memory outlives them.
    for (from, to) in [
        ("(def size 0.4)", ""),
        ("(def size 0.4)", "(def size (wall))"),
        ("(def size 0.4)", "(def size (first 1)) (defn first [x] x)"),
        ("(def size 0.4)", "(def size 0.4) (def size 0.4)"),
        ("(defn wall [n]", "(defn wall [n m]"),
        ("(ball red)", "(ball blue)"),
        ("(odd 3)", "(odd 3"),
    ] {
        let wrong = source.replace(from, to);
        assert_ne!(wrong, source);
        go(&wrong).unwrap_err();
        go(source).unwrap();
    }
    go(&source.replace("(ball red)", "(ball blue)")).unwrap_err();
    quick(source);
    // A def that comes before what it needs is wrong, though it was right.
    let two = "(defn f [x] (g x)) (defn g [x] x) (def r (f 1)) (defn myshape [] (sphere :radius r))";
    go(two).unwrap();
    go("(defn f [x] (g x)) (def r (f 1)) (defn g [x] x) (defn myshape [] (sphere :radius r))")
        .unwrap_err();
    go(two).unwrap();
}

#[test]
fn a_file_is_read_in_pieces_as_it_is_whole() {
    let whole = |source: &str| {
        let forms = syntax::parse(source).ok()?;
        Some(forms.into_iter().map(|f| (f.line, f)).collect::<Vec<_>>())
    };
    let apart = |source: &str| {
        let pieces = syntax::pieces(source)?.into_iter();
        let read = |(place, line): (std::ops::Range<usize>, usize)| {
            let mut forms = syntax::parse_from(line, &source[place]).ok()?;
            assert_eq!(forms.len(), 1);
            forms.pop().map(|f| (f.line, f))
        };
        pieces.map(read).collect::<Option<Vec<_>>>()
    };
    fn alike(a: &syntax::Form, b: &syntax::Form) -> bool {
        use syntax::Expr::{Call, Vector};
        let below = match (&a.expr, &b.expr) {
            (Call(a), Call(b)) | (Vector(a), Vector(b)) => {
                a.iter().zip(b).all(|(a, b)| alike(a, b))
            }
            _ => true,
        };
        a.line == b.line && a.same(b) && below
    }
    let check = |source: &str, simple: bool| {
        let (whole, apart) = (whole(source), apart(source));
        assert!(!simple || apart.is_some(), "{source}");
        if let Some(apart) = apart {
            let whole = whole.expect(source);
            assert_eq!(whole.len(), apart.len(), "{source}");
            assert!(
                whole.iter().zip(&apart).all(|(a, b)| alike(&a.1, &b.1)),
                "{source}"
            );
        }
    };
    for source in [
        "",
        "\u{feff}(def a 1)\r\n; (\r\n, (def b \"(;\\\"é\\\\\") ; \"\n(def c [1 ; )\n 2])(def d é)",
        "(def a 1) ; ends here (",
    ] {
        check(source, true);
    }
    for source in [
        "a (b)",
        "(a))",
        "(a",
        "(a]",
        "[a]",
        "(a \"b\n\")",
        "(a \"b\\",
        "\"(\" (a)",
        "(a \"\\q\")",
        "\u{a0}(a)",
        "(a \"\\\n\")",
    ] {
        check(source, false);
    }
    for (source, _) in examples().1 {
        check(&source, true);
    }
}

/// The files in examples and the functions they draw.
fn examples() -> (PathBuf, Vec<(String, String)>) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let files = std::fs::read_dir(&folder)
        .unwrap()
        .map(|f| f.unwrap().path());
    let files = files.filter(|path| path.extension().is_some_and(|e| e == "slime"));
    let files = files.map(|path| {
        let source = std::fs::read_to_string(&path).unwrap();
        let name = path
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .replace('_', "-");
        let own = source.contains(&format!("(defn {name} "));
        (source, if own { name } else { "myshape".into() })
    });
    let files = files.collect();
    (folder, files)
}

#[test]
fn example_controls_work_at_both_ends() {
    let (folder, files) = examples();
    for (source, entry) in files {
        let mut p = encode_with(&source, &entry, &[], &folder).unwrap();
        assert!(p.missing.is_empty(), "{entry}: {:?}", p.missing);
        for i in 0..p.params.len() {
            let param = &p.params[i];
            let usual = param.value;
            let ends = if param.switch {
                [0.0, 1.0]
            } else {
                let span = crate::span(param);
                assert!(span.contains(&usual), "{entry}: {}", param.name);
                [*span.start(), *span.end()]
            };
            for value in ends {
                p.params[i].value = value;
                p.refresh()
                    .unwrap_or_else(|e| panic!("{entry} {}={value}: {e}", p.params[i].name));
                assert!(p.missing.is_empty(), "{entry}: {:?}", p.missing);
            }
            p.params[i].value = usual;
        }
    }
}

#[test]
fn an_edited_example_is_as_if_built_anew() {
    let (folder, files) = examples();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let one = || {
        while let Some((source, entry)) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            edited(source, entry, &folder).unwrap();
            let number = |(place, word): (std::ops::Range<usize>, &str)| {
                Some((place, word.parse::<f32>().ok()?))
            };
            let numbers: Vec<_> = syntax::tokens(source).filter_map(number).collect();
            // Each edit is made to the file that the one before has left.
            let mut source = source.clone();
            let step = numbers.len().div_ceil(8);
            for (place, x) in numbers.iter().step_by(step).rev() {
                source.replace_range(place.clone(), &(x * 0.75).to_string());
                // Some numbers must be whole, or not below others.
                let _ = edited(&source, entry, &folder);
            }
        }
    };
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(one);
        }
    });
}

/// Moves each parameter there and back, and compares with a program that is
/// built from nothing.
fn same_as_anew(source: &str, entry: &str, folder: &Path) {
    let encode = |chosen: &[Parameter]| encode_as(source, entry, chosen, folder, is_bare(entry));
    let mut p = encode(&[]).unwrap();
    for i in 0..p.params.len() {
        let usual = p.params[i].value;
        for value in [usual * 1.1 + 0.01, usual * 0.9, usual] {
            p.params[i].value = value;
            let quick = p.refresh();
            // On another thread, so that the memory of this one stays.
            let anew = std::thread::scope(|threads| {
                let build = || encode(&p.params);
                threads.spawn(build).join().unwrap()
            });
            let Ok(anew) = anew else {
                assert_eq!(quick.err(), anew.err());
                continue;
            };
            quick.unwrap();
            assert!(*p.ops == written_anew(), "{entry} {}", p.params[i].name);
            assert!(
                painted(&p) == painted(&anew),
                "{entry} {}",
                p.params[i].name
            );
            assert_eq!(p.span, anew.span);
            assert_eq!(p.missing, anew.missing);
            assert_eq!(format!("{:?}", p.cards), format!("{:?}", anew.cards));
        }
    }
}

#[test]
fn a_quick_refresh_gives_what_building_anew_does() {
    let source = "(def red (material :color [1 0 0]))
        (def ball (sphere :radius 0.4))
        (defn post [h m] (paint m (cylinder :radius 0.1 :height h)))
        (defn on [m] (translate [0 2 0] (paint m ball)))
        (defn field [n] (scatter :count n (union (post 0.3 red) (card \"no.png\")) (box :size [9 1 9])))
        (defn myshape [[h :default 1] [tint :default 0.5] [which :default 1]] (union
            (for [i (range 4)] (translate [i 0 0] (post (+ h i) red)))
            (on (material :color [tint 0 1]))
            (if (< which 1) (on (material :color \"gone.png\")) (on red))
            (field 5)
            (translate [0 9 0] (field (floor (* 9 h))))))";
    same_as_anew(source, "myshape", Path::new(""));
    let (folder, files) = examples();
    for (source, entry) in files {
        same_as_anew(&source, &entry, &folder);
    }
}

#[test]
fn records_are_copied_wherever_a_shape_comes_back() {
    // The block has walls in it. What is around them changes: a move, a
    // paint, a blend, a cutter and how many shapes come before.
    let source =
        "(defn wall [n] (for [i (range n)] (translate [(* i i) 0 0] (rotate [0 i 0] (box)))))
        (defn block [a] (union (translate [0 0 9] (wall 90)) (translate [0 0 20] (wall 91))
            (translate [0 a 40] (sphere))))
        (defn myshape [[a :default 1] [b :default 1] [n :default 1]] (union
            (for [i (range n)] (translate [0 0 (* -3 (+ i 1))] (torus)))
            (block a)
            (translate [0 b 100] (paint (material :color [(* 0.1 b) 0 0]) (block 1)))
            (translate [0 0 200] (union :smooth (* 0.1 b) (block a) (sphere)))
            (translate [0 0 300] (difference (block a) (scale (+ 1 b) (wall 92))))
            (translate [0 0 400] (mirror [1 0 0] (block a)))))";
    let mut p = encode(source).unwrap();
    let values = [
        [1, 1, 1],
        [2, 1, 1],
        [2, 2, 1],
        [2, 2, 9],
        [1, 2, 0],
        [1, 1, 1],
    ];
    for (i, value) in values.into_iter().cycle().take(18).enumerate() {
        for (p, value) in p.params.iter_mut().zip(value) {
            p.value = value as _;
        }
        p.refresh().unwrap();
        assert!(*p.ops == written_anew(), "{i}");
        // All that is remembered is where it says.
        let copied = MEMORY.with_borrow(|m| {
            let m = m.as_ref().unwrap();
            let (_, shape) = m.shape.as_ref().unwrap();
            let written = m.written.as_ref().unwrap();
            let (ops, blocks) = shape.program_after(Some(written)).unwrap();
            assert!(ops == *p.ops);
            blocks.len()
        });
        assert!(copied > 8, "{copied}");
    }
}

#[test]
fn a_refresh_only_makes_what_changed_and_forgets_in_the_end() {
    let source = "(defn wall [n] (for [i (range n)] (translate [i 0 0] (box))))
        (defn myshape [[a :default 1]] (union (wall 4000) (translate [0 a 0] (sphere))))";
    let mut p = encode(source).unwrap();
    let made = || MEMORY.with_borrow(|m| m.as_ref().unwrap().made.clone());
    let first = made()[0].1;
    p.params[0].value = 2.0;
    p.refresh().unwrap();
    assert!(made()[1].1 * 8 < first, "{:?}", made());
    // A model that changes as a whole does not pile up.
    let source = "(defn wall [n a] (for [i (range n)] (translate [i a 0] (box))))
        (defn myshape [[a :default 1]] (union (wall 4000 a) (wall 4000 (+ a 2)) (wall 4000 (+ a 4))))";
    let mut p = encode(source).unwrap();
    for i in 0..60 {
        p.params[0].value = 2.0 + i as f32;
        p.refresh().unwrap();
    }
    let made = made();
    assert!(made.len() < 40, "{}", made.len());
    let known = MEMORY.with_borrow(|m| m.as_ref().unwrap().known.len());
    assert!(known <= 3 * made.len() + 3, "{known}");
}

type Contact = fn(&str, &str, &[Parameter], &Path, &str, Option<f32>) -> Result<String>;

fn contact(find: Contact, source: &str, names: &str) -> Vec<String> {
    contact_beyond(find, source, names, None)
}

fn contact_beyond(
    find: Contact,
    source: &str,
    names: &str,
    margin: Option<f32>,
) -> Vec<String> {
    let text = find(source, "myshape", &[], Path::new(""), names, margin);
    let text = text.unwrap_or_else(|e| panic!("{e}"));
    let line = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    text.lines().map(line).collect()
}

/// How deep each pair is, by the names of both.
fn depths(source: &str, names: &str) -> Vec<(String, f32)> {
    let rows = contact(super::overlaps, source, names);
    let row = |row: &String| {
        let cells: Vec<&str> = row.split(' ').collect();
        (cells[..2].join(" "), cells[2].parse().unwrap())
    };
    rows.iter().skip(1).map(row).collect()
}

#[test]
fn overlaps_go_by_the_shapes() {
    let two = |b: &str| {
        format!(
            "(defn a [] (sphere :radius 1)) (defn b [] {b})
            (defn myshape [] (union (a) (b)))"
        )
    };
    let none = ["no overlaps found"];
    for (b, deep) in [
        ("(translate [1.8 0 0] (sphere :radius 1))", 0.2),
        // A thin wall through the middle, far thinner than a grid would see.
        ("(box :size [0.004 3 3])", 0.004),
        // The corner of a turned box, 0.1 in: measured to its sides, that is less.
        ("(translate [2.314 0 0] (rotate [0 0 (/ pi 4)] (box :size 2)))", 0.083),
    ] {
        let found = depths(&two(b), "a,b");
        assert_eq!(found.len(), 1, "{b}");
        assert_eq!(found[0].0, "a b");
        assert!((found[0].1 - deep).abs() < 0.06 * deep, "{b}: {found:?}");
        assert_eq!(depths(&two(b), ""), found);
    }
    for b in [
        "(translate [2 0 0] (sphere :radius 1))",
        // Their boxes overlap, and they do not.
        "(translate [1.5 1.5 0] (sphere :radius 1))",
        // A sphere in a hole that fits it.
        "(difference (box :size 3) (sphere :radius 1.05))",
    ] {
        assert_eq!(contact(super::overlaps, &two(b), "a,b"), none, "{b}");
    }
    // Touching over a whole sphere takes too long to settle, and is no overlap.
    let fits = two("(difference (box :size 3) (sphere :radius 1))");
    assert_eq!(contact(super::overlaps, &fits, ""), none);
    let alone = super::overlaps(&two("(box)"), "myshape", &[], Path::new(""), "a", None);
    assert!(alone.unwrap_err().contains("two parts"));
    let missing = super::overlaps(&two("(box)"), "myshape", &[], Path::new(""), "c", None);
    assert!(missing.unwrap_err().contains("--overlaps: the file has no"));
}

#[test]
fn overlaps_see_parts_where_they_stand() {
    // Moved, turned, scaled, mirrored and with a hole cut around the rod.
    let source = |hole: &str| {
        format!(
            "(defn rod [] (cylinder :radius 0.2 :height 4))
            (defn plate [] (box :size [2 0.5 2]))
            (defn hole [] (cylinder :radius {hole} :height 1))
            (defn pair [] (union (rod) (difference (plate) (hole))))
            (defn myshape []
              (mirror [1 0 0] (translate [9 0 0] (scale 2 (rotate [0.3 0 1] (pair))))))"
        )
    };
    assert_eq!(contact(super::overlaps, &source("0.21"), "rod,plate"), ["no overlaps found"]);
    let found = depths(&source("0.1"), "rod,plate");
    let names: Vec<_> = found.iter().map(|(names, _)| names.as_str()).collect();
    assert_eq!(names, ["rod#1 plate#1", "rod#2 plate#2"], "{found:?}");
    // The cutter itself is not there, so nothing can be inside it.
    assert_eq!(depths(&source("0.21"), "rod,plate,hole"), []);
}

#[test]
fn without_names_things_are_compared_and_not_their_pieces() {
    // The stem and the head of a pin overlap, as they should. The floor is
    // a shape of the scene itself.
    let source = "(defn stem [] (cylinder :radius 0.1 :height 2))
        (defn pin [] (union (stem) (translate [0 1 0] (sphere :radius 0.3))))
        (defn pins [] (union (pin) (translate [0.5 0 0] (pin))))
        (defn myshape [] (union (pins) (translate [0 -1.4 0] (box :size [4 1 4]))))";
    let found = depths(source, "");
    let names: Vec<_> = found.iter().map(|(names, _)| names.as_str()).collect();
    assert_eq!(names.len(), 3, "{found:?}");
    assert!(names.contains(&"pins/pin#1 pins/pin#2"), "{names:?}");
    assert!(names.contains(&"pins/pin#2 myshape"), "{names:?}");
}

#[test]
fn floaters_touch_nothing() {
    let source = |body: &str| {
        format!(
            "(defn hall [] (difference (box :size [20 10 20]) (box :size [19 9 19])))
            (defn crate [] (box :size 1))
            (defn ball [] (sphere :radius 0.5))
            (defn myshape [] (union (hall) {body}))"
        )
    };
    let find = |body: &str| contact(super::floaters, &source(body), "");
    let head = "part gap nearest";
    let none = ["nothing floats"];
    for body in [
        // On the floor, under the ceiling, against a wall, and on an edge.
        "(translate [0 -4 0] (crate))",
        "(translate [0 4 0] (crate))",
        "(translate [9 0 0] (crate))",
        "(translate [0 -3.79289 0] (rotate [0 0 (/ pi 4)] (crate)))",
        // Pushed into the ceiling, and a ball that touches in one point.
        "(translate [0 4.2 0] (crate))",
        "(translate [0 4 0] (ball))",
        // Beside something that is held.
        "(translate [0 -4 0] (crate)) (translate [1 -3.8 0] (crate))",
    ] {
        assert_eq!(find(body), none, "{body}");
    }
    // A lamp just under the ceiling, and one that is nearer to a crate.
    let found = find("(translate [0 3.95 0] (ball))");
    assert_eq!(found, [head, "ball 0.05 hall"]);
    let found = find("(translate [0 -4 0] (crate)) (translate [0 -2.8 0] (ball))");
    assert_eq!(found, [head, "ball 0.2 crate"]);
    // Their boxes overlap, and they do not touch.
    let found = find("(translate [0 -4 0] (ball)) (translate [0.8 -3.2 0] (ball))");
    assert_eq!(found[0], head);
    assert!(found[1].starts_with("ball#2 0.13"), "{found:?}");
    // What is not named can be touched too, and the model stands on a floor.
    let found = contact(super::floaters, &source("(translate [0 -4 0] (ball))"), "ball");
    assert_eq!(found, none);
    let free = "(defn a [] (box :size 1)) (defn b [] (translate [3 2 0] (sphere :radius 0.5)))
        (defn myshape [] (union (a) (b)))";
    let found = contact(super::floaters, free, "");
    assert!(found[1].starts_with("b 2") && found[1].ends_with("the floor"), "{found:?}");
}

#[test]
fn a_margin_is_what_overlaps_and_gaps_have_to_exceed() {
    // The second box is this much higher than one that stands on the first.
    let source = |gap: f32| {
        format!(
            "(defn a [] (box :size 1)) (defn b [] (translate [0 {} 0] (box :size 1)))
            (defn myshape [] (union (a) (b)))",
            1.0 + gap
        )
    };
    let rows = |find: Contact, gap: f32, margin: Option<f32>| {
        contact_beyond(find, &source(gap), "", margin).len() - 1
    };
    for (gap, margin, listed) in [
        (0.05, None, 1),
        (0.05, Some(0.04), 1),
        (0.05, Some(0.06), 0),
        (0.0015, None, 0),
        (0.0015, Some(0.001), 1),
        (0.5, Some(0.6), 0),
    ] {
        assert_eq!(rows(super::floaters, gap, margin), listed, "{gap} {margin:?}");
    }
    for (deep, margin, listed) in [
        (0.05, None, 1),
        (0.05, Some(0.04), 1),
        (0.05, Some(0.06), 0),
        (0.5, Some(0.6), 0),
    ] {
        assert_eq!(rows(super::overlaps, -deep, margin), listed, "{deep} {margin:?}");
    }
}

#[test]
fn a_radius_and_a_height_are_whole_words() {
    let error = |call: &str| encode(&format!("(defn myshape [] {call})")).unwrap_err();
    assert!(error("(sphere :r 1)").ends_with("unexpected argument :r. Write :radius"));
    assert!(error("(cylinder :h 1)").ends_with("unexpected argument :h. Write :height"));
}

/// The distance of a model at some places.
fn distances(shape: &str, points: &[[f32; 3]]) -> Vec<f32> {
    measure::distances(&body(shape).unwrap_or_else(|e| panic!("{shape}: {e}")), points)
}
/// Places all over a cube around the origin.
fn everywhere(reach: f32) -> Vec<[f32; 3]> {
    let point = |i: u32| [0, 1, 2].map(|k| reach * (2.0 * params::random(&[i as f32, k as f32]) - 1.0));
    (0..2000).map(point).collect()
}

#[test]
fn a_bevel_is_a_plane_between_the_two_surfaces() {
    // A floor and a wall. What is added goes from 0.4 along one to 0.4 up the other.
    let floor = "(box :corners [[-9 -9 -9] [9 0 9]]) (box :corners [[-9 -9 -9] [0 9 9]])";
    let on = [[0.0, 0.4, 0.0], [0.1, 0.3, 0.0], [0.2, 0.2, 1.0], [0.3, 0.1, 2.0], [0.4, 0.0, 0.0]];
    for d in distances(&format!("(union :bevel 0.4 {floor})"), &on) {
        assert!(d.abs() < 1e-5, "{d}");
    }
    // The edge of a block loses as much.
    let on = on.map(|p| p.map(|x| -x));
    for cut in [
        "(intersection :bevel 0.4 (box :corners [[-9 -9 -9] [9 0 9]]) (box :corners [[-9 -9 -9] [0 9 9]]))",
        "(difference :bevel 0.4 (box :corners [[-9 -9 -9] [9 0 9]]) (box :corners [[0 -9 -9] [9 9 9]]))",
    ] {
        for d in distances(cut, &on) {
            assert!(d.abs() < 1e-5, "{cut}: {d}");
        }
    }
    // It reaches no farther than a smooth one of the same width does, and no distance
    // grows faster than the way to the sample, or a ray would go through it.
    let blend = |blend: &str| format!("(union {blend} (box) (translate [0.8 0.6 0] (sphere)))");
    let points = everywhere(2.0);
    let hard = distances(&blend(""), &points);
    let bevel = distances(&blend(":bevel 0.5"), &points);
    let smooth = distances(&blend(":smooth 0.5"), &points);
    for ((hard, bevel), smooth) in hard.iter().zip(&bevel).zip(&smooth) {
        assert!(bevel <= smooth && *bevel >= hard - 0.2501);
        assert_eq!(bevel == hard, smooth == hard);
    }
    for (a, b) in points.iter().zip(&bevel).zip(points.iter().zip(&bevel).skip(1)).map(|((p, d), (q, e))| {
        ((d - e).abs(), (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>().sqrt())
    }) {
        assert!(a <= b + 1e-5, "{a} {b}");
    }
    for count in [2, 3, 12] {
        let many = format!("(for [i (range {count})] (box :size [4 0.2 4]))");
        let p = body(&format!("(union :bevel 0.8 {many})")).unwrap();
        let top = p.bound.unwrap().half[1];
        let most = measure::distances(&p, &[[0.0, top, 0.0]])[0];
        assert!((-1e-5..0.01).contains(&most), "{count}: {most}");
    }
}

#[test]
fn a_solid_without_its_edges_is_no_larger() {
    let points = everywhere(2.0);
    for (solid, edges) in [
        ("box :size [1 2 3]", true),
        ("box :size 0.8 :from [0 0 0] :to [1 1 0]", true),
        ("box :corners [[0 0 0] [1 1 1]]", true),
        ("cylinder", true),
        ("cylinder :radius 0.4 :from [0 0 0] :to [1 1 0]", true),
        ("cone :radius 0.8 :top 0.5", true),
        ("cone :radius 0.5 :top 0.8", true),
        ("cone", true),
        ("sphere", false),
        ("capsule", false),
        ("torus", false),
    ] {
        let plain = body(&format!("({solid})")).unwrap();
        let hard = measure::distances(&plain, &points);
        for blend in ["smooth", "bevel"] {
            // Much too wide only takes off as much as there is.
            for width in [0.2, 9.0] {
                let soft = format!("({solid} :{blend} {width})");
                let p = body(&soft).unwrap();
                let pairs = measure::distances(&p, &points);
                assert!(pairs.iter().zip(&hard).all(|(s, h)| *s >= h - 1e-4), "{soft}");
                assert!(pairs.iter().any(|d| *d < 0.0), "{soft}");
                assert_eq!(p.ops != plain.ops, edges, "{soft}");
                // No distance grows faster than the way to the sample.
                for ((a, d), (b, e)) in points.iter().zip(&pairs).zip(points.iter().zip(&pairs).skip(1)) {
                    let apart = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                    assert!((d - e).abs() <= apart + 1e-4, "{soft}");
                }
                let whole = solid.starts_with("box :size [") || solid == "cylinder";
                for (a, b) in p.span.as_flattened().iter().zip(plain.span.as_flattened()) {
                    assert!(!whole || (a - b).abs() < 1e-5, "{soft}: {:?}", p.span);
                }
            }
        }
        assert_eq!(body(&format!("({solid} :smooth 0)")).unwrap().ops, plain.ops);
        assert!(body(&format!("({solid} :smooth -1)")).is_err());
        assert!(body(&format!("({solid} :smooth 1 :bevel 1)")).is_err());
    }
}

#[test]
fn a_cut_edge_starts_as_far_from_it_on_both_faces() {
    let on = |shape: &str, points: &[[f32; 3]]| {
        for (d, p) in distances(shape, points).iter().zip(points) {
            assert!(d.abs() < 1e-5, "{shape} at {p:?}: {d}");
        }
    };
    let bevel = [[1.0, 1.8, 0.0], [0.9, 1.9, 0.5], [0.8, 2.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    on("(box :size [2 4 6] :bevel 0.2)", &bevel);
    on("(box :size [2 4 6] :bevel 0.2)", &bevel.map(|[x, y, _]| [-x, 0.0, y + 1.0]));
    on("(cylinder :radius 1 :height 4 :bevel 0.2)", &bevel.map(|[x, y, _]| [0.6 * x, -y, 0.8 * x]));
    let r = 1.0 - 0.2 + 0.2 * std::f32::consts::FRAC_1_SQRT_2;
    let smooth = [[1.0, 1.8, 0.0], [r, r + 1.0, 0.5], [0.8, 2.0, 0.0], [1.0, 0.0, 0.0]];
    on("(box :size [2 4 6] :smooth 0.2)", &smooth);
    on("(cylinder :radius 1 :height 4 :smooth 0.2)", &smooth.map(|[x, y, _]| [0.6 * x, -y, 0.8 * x]));
    // The same solid as its outline turned around, on the same side everywhere.
    let points = everywhere(1.2);
    let wall = 0.5f32.hypot(1.4);
    let down = |r: f32, y: f32, s: f32| [r + s * 0.2 * 0.5 / wall, y - s * 0.2 * 1.4 / wall];
    let ([a, b], [c, d]) = (down(0.3, 0.7, 1.0), down(0.8, -0.7, -1.0));
    for (cone, outline) in [
        ("(cone :radius 0.8 :top 0.3 :height 1.4 :bevel 0.2)", format!("[0 -0.7] [0.6 -0.7] [{c} {d}] [{a} {b}] [0.1 0.7] [0 0.7]")),
        ("(rotate [pi 0 0] (cone :radius 0.3 :top 0.8 :height 1.4 :bevel 0.2))", format!("[0 -0.7] [0.6 -0.7] [{c} {d}] [{a} {b}] [0.1 0.7] [0 0.7]")),
    ] {
        let turned = distances(&format!("(revolve (polygon [{outline}]))"), &points);
        for ((a, b), p) in distances(cone, &points).iter().zip(&turned).zip(&points) {
            assert!(b.abs() < 1e-4 || (*a < 0.0) == (*b < 0.0), "{cone} at {p:?}: {a}, not {b}");
        }
    }
    // A tip has no rim to cut, and is made round.
    on("(cone :radius 1 :height 2 :bevel 0.2)", &[[0.0, 1.0, 0.0], [0.5, 0.0, 0.0], [0.8, -1.0, 0.0]]);
    let round = distances("(cone :radius 1 :height 2 :smooth 0.2)", &[[0.0, 1.0, 0.0], [0.0, 0.7, 0.0], [0.5, 0.0, 0.0], [0.0, -1.0, 0.0]]);
    assert!(round[0] > 0.1 && round[1] < 0.0 && round[2].abs() < 1e-5 && round[3].abs() < 1e-5, "{round:?}");
}

const STAR: &str = "(polygon (for [i (range 10)] (let [r (if (= (mod i 2) 0) 1.1 0.55) turn (* i (/ pi 5))] [(* r (sin turn)) (* r (cos turn))])) CUT)";
const BENT: &str = "(polyline [[-1 0 0] [-0.9 0.1 0] [-0.5 0.3 0.1] [0 0.4 0.3] [0.6 0.2 0.5] [1 0 0.5]])";

#[test]
fn what_is_cut_off_an_extrusion_or_a_sweep_is_never_missed() {
    let points = everywhere(1.8);
    let star = |cut: &str| STAR.replace("CUT", cut);
    let shapes = [
        format!("(extrude 0.7 {} CUT)", star("")),
        format!("(extrude 0.7 {} CUT)", star(":bevel 0.1")),
        format!("(extrude :from [0 0 0] :to [0.5 1 0] {} CUT)", star(":smooth 0.1")),
        "(extrude 1 (rectangle :size [1 2] :bevel 0.2) CUT)".into(),
        "(extrude 1.5 :taper 0.3 (rectangle :size 2) CUT)".into(),
        "(extrude 1.5 :taper 0 (circle :radius 1) CUT)".into(),
        format!("(sweep {BENT} (rectangle :size [0.8 0.5] :smooth 0.1) CUT)"),
        format!("(sweep {BENT} (circle :radius 0.4) CUT)"),
        format!("(sweep :taper 0.4 {BENT} (circle :radius 0.5) CUT)"),
        format!("(sweep :taper 1.8 {BENT} (rectangle :size [0.5 0.6]) CUT)"),
    ];
    for shape in shapes {
        let hard = distances(&shape.replace("CUT", ""), &points);
        for cut in [":smooth 0.15", ":bevel 0.15", ":smooth 9", ":bevel 9"] {
            let name = shape.replace("CUT", cut);
            let soft = distances(&name, &points);
            let inside: Vec<_> = points.iter().zip(&soft).filter(|(_, d)| **d < 0.0).collect();
            assert!(!inside.is_empty(), "{name}");
            let mut less = false;
            for ((p, s), h) in points.iter().zip(&soft).zip(&hard) {
                assert!(*s > 0.0 || *h <= 0.0, "{name} is larger at {p:?}: {s}, {h}");
                less |= *s > 0.0 && *h < 0.0;
                // A ray that goes as far as it is told never passes through.
                let near = |q: &[f32; 3]| curve::length(curve::sub(*p, *q));
                let nearest = inside.iter().map(|(q, _)| near(q)).fold(f32::MAX, f32::min);
                assert!(*s <= nearest * 1.001 + 1e-4, "{name} at {p:?}: {s}, not {nearest}");
            }
            // A narrow edge can lie between the samples.
            assert!(less || !cut.ends_with('9'), "{name}");
        }
    }
}

#[test]
fn profiles_and_what_is_made_of_them_lose_the_same_edges() {
    let points = everywhere(1.5);
    let same = |a: &str, b: &str, near: f32| {
        for ((a_, b_), p) in distances(a, &points).iter().zip(distances(b, &points)).zip(&points) {
            // The two can count a distance to a slope in another way, but not where that is.
            let fits = if near > 0.0 { (a_ - b_).abs() < near } else { (*a_ < 0.0) == (b_ < 0.0) || b_.abs() < 1e-4 };
            assert!(fits, "{a} at {p:?}: {a_}, and {b}: {b_}");
        }
    };
    let corners = "[[1 0.5] [-1 0.5] [-1 -0.5] [1 -0.5]]";
    for (cut, near) in [(":smooth 0.2", 1e-4), (":bevel 0.2", 0.0), (":smooth 0.5", 1e-4), (":bevel 9", 0.0)] {
        // Whichever way around the corners are given.
        for corners in [corners, "[[1 0.5] [1 -0.5] [-1 -0.5] [-1 0.5]]", "[[1 0.5] [0 0.5] [-1 0.5] [-1 -0.5] [-1 -0.5] [1 -0.5] [1 0.5]]"] {
            if cut.ends_with("0.2") || !corners.contains("[0 0.5]") {
                same(&format!("(extrude 1 (polygon {corners} {cut}))"), &format!("(extrude 1 (rectangle :size [2 1] {cut}))"), near);
            }
        }
    }
    for cut in [":smooth 0.2", ":bevel 0.2"] {
        let rod = format!("(rotate [(/ pi 2) 0 0] (cylinder :radius 0.6 :height 1.4 {cut}))");
        same(&format!("(extrude 1.4 (circle :radius 0.6) {cut})"), &rod, 1e-4);
        same(&format!("(sweep (polyline [[0 0 -0.7] [0 0 0.7]]) (circle :radius 0.6) {cut})"), &rod, 1e-4);
        // Many short pieces are as good as one, also where an edge is wider than they are.
        let steps = "(polyline (for [i (range 21)] [0 0 (- (* 0.07 i) 0.7)]))";
        same(&format!("(sweep {steps} (circle :radius 0.6) {cut})"), &rod, 0.0);
        let taper = |path: &str| format!("(sweep :taper 0.5 {path} (rectangle :size 1) {cut})");
        same(&taper(steps), &taper("(polyline [[0 0 -0.7] [0 0 0.7]])"), 0.0);
        // The edges of what is spun around are the corners of the outline.
        let cylinder = format!("(cylinder :radius 1 :height 1 {cut})");
        same(&format!("(revolve (rectangle :size [2 1] {cut}))"), &cylinder, 1e-4);
        // One without ends has no rims.
        let ring = "(sweep (polyline [[-1 0 -1] [1 0 -1] [1 0 1] [-1 0 -1]]) (circle :radius 0.2) CUT)";
        let [plain, cut] = ["", cut].map(|cut| body(&ring.replace("CUT", cut)).unwrap().ops);
        assert_eq!(plain, cut);
    }
    let rims = body("(sweep (polyline [[0 0 0] [4 0 0]]) (rectangle :size 1) :bevel 0.1)").unwrap();
    let listing = rims.listing().to_string();
    for line in ["TRIM cut off by 0.1", "plane of the first end -1 0 0 ", "plane of the last end 1 0 0 -4", "first end up to 0.1 along the path, last end from 3.9", "SWEEP along 2 points"] {
        assert!(listing.contains(line), "{line} is not in {listing}");
    }
    // A corner that points inwards is filled as much as the others are cut.
    let hook = "(extrude 1 (polygon [[-1 -1] [1 -1] [1 0] [0 0] [0 1] [-1 1]] :bevel 0.4))";
    for d in distances(hook, &[[0.0, 0.4, 0.0], [0.2, 0.2, 0.0], [0.4, 0.0, 0.0], [0.8, -0.2, 0.0]]) {
        assert!(d.abs() < 1e-5 , "{d}");
    }
    for wrong in ["(rectangle :bevel -1)", "(polygon [[0 0] [1 0] [0 1]] :smooth 1 :bevel 1)"] {
        assert!(body(&format!("(extrude 1 {wrong})")).is_err());
    }
}

#[test]
fn what_follows_a_cut_solid_stays_in_its_place() {
    let points = everywhere(2.0);
    let parts = ["(translate [0.5 0 0] (rotate [0.3 0 0.4] (box :size 1 :bevel 0.2)))", "(translate [-0.6 0.3 0] (cylinder :bevel 0.1))", "(box :size 0.9 :smooth 0.2)"];
    let all = distances(&format!("(union {})", parts.join(" ")), &points);
    let each = parts.map(|part| distances(part, &points));
    for (i, d) in all.iter().enumerate() {
        let nearest = each.iter().map(|e| e[i]).fold(f32::MAX, f32::min);
        // Far off, a box that is skipped only says that it is no nearer.
        assert!((d - nearest).abs() < 1e-5, "{d} {nearest}");
    }
    let small = distances("(box :size 2 :bevel 0.4)", &points);
    let places = points.iter().map(|p| p.map(|x| x * 2.0)).collect::<Vec<_>>();
    for (large, small) in distances("(scale 2 (box :size 2 :bevel 0.4))", &places).iter().zip(small) {
        assert!((large - 2.0 * small).abs() < 1e-4);
    }
}

#[test]
fn corners_are_as_good_as_a_size_and_a_place() {
    let same = |a: &str, b: &str| {
        assert_eq!(body(a).unwrap().ops, body(b).unwrap().ops, "{a}");
    };
    let box_there = "(translate [2.5 3.5 4.5] (box :size [3 3 3]))";
    same("(box :corners [[1 2 3] [4 5 6]])", box_there);
    same("(box :corners [[4 2 6] [1 5 3]])", box_there);
    same("(box :corners [[-1 -1 -1] [1 1 1]])", "(box :size 2)");
    same(
        "(extrude 1 (rectangle :corners [[0 0] [2 1]]))",
        "(extrude 1 (translate [1 0.5] (rectangle :size [2 1])))",
    );
    // The two points say where it goes, and a size is then that of its section.
    same(
        "(box :corners [[1 2 3] [4 5 6]] :from [0 0 0] :to [1 2 0] :size 0.1)",
        "(box :from [0 0 0] :to [1 2 0] :size 0.1)",
    );
    for (wrong, why) in [
        ("(box :corners [[0 0 0] [1 1 1]] :size 2)", "Leave :size out"),
        ("(box :corners [[0 0 0] [1 0 1]])", "one plane"),
        ("(box :corners [[0 0] [1 1]])", "two opposite corners"),
        ("(box :corners [[0 0 0]])", "two opposite corners"),
        ("(box :corners 3)", "two opposite corners"),
        ("(extrude 1 (rectangle :corners [[0 0 0] [1 1 1]]))", "[[1 2] [3 4]]"),
        ("(sphere :corners [[0 0 0] [1 1 1]])", "unexpected argument"),
    ] {
        let error = body(wrong).unwrap_err();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

#[test]
fn x_y_and_z_are_the_first_items() {
    let same = |a: &str, b: &str| {
        let size = |x: &str| body(&format!("(box :size {x})")).unwrap().ops;
        assert_eq!(size(a), size(b), "{a}");
    };
    same("[(x [1 2 3]) (y [1 2 3]) (z [1 2 3])]", "[1 2 3]");
    same("(y [1 2])", "2");
    same("(x [[1 2 3] 4])", "[1 2 3]");
    // A number can still have one of these names, also beside a call.
    same("(let [x [4 5 6] y 2] [(x x) y (z x)])", "[4 2 6]");
    same("(let [[x y z] [1 2 3]] [(y [x z]) y x])", "[3 2 1]");
    for (wrong, why) in [
        ("(box :size (z [1 2]))", "z has no item 2 in a list of 2"),
        ("(box :size (x 3))", "expected a vector or list"),
        ("(box :size (x [1 2] 1))", "too many"),
        ("(box :size (nth [1 2] 1))", "unknown function 'nth'"),
        ("(let [y (fn [a] a)] (box))", "y is built in"),
    ] {
        let error = body(wrong).unwrap_err();
        assert!(error.contains(why), "{wrong}: {error}");
    }
}

const PAINTS: &str = "(def red (material :color [1 0 0])) (def blue (material :color [0 0 1])) ";

#[test]
fn only_what_is_painted_is_drawn() {
    let build = |shape: &str| {
        let source = format!("{PAINTS}(defn f [] {shape})");
        encode_with(&source, "f", &[], Path::new("")).map_err(|e| format!("{shape}: {e}"))
    };
    let ball = "(translate [3 0 0] (sphere))";
    // What is left is the same as if the rest had never been there.
    for (shape, left) in [
        ("(union (paint red (box)) BALL)", "(union (paint red (box)))"),
        ("(union BALL (paint red (box)) (torus))", "(union (paint red (box)))"),
        ("(paint blue (union (paint red (box)) BALL))", "(paint blue (union (paint red (box)) BALL))"),
        ("(union :smooth 0.2 (paint red (box)) (paint red BALL) (torus))", "(union :smooth 0.2 (paint red (box)) (paint red BALL))"),
        ("(scale 2 (mirror [0 1 0] (union (paint red (box)) BALL)))", "(scale 2 (mirror [0 1 0] (union (paint red (box)))))"),
        ("(array 3 [0 9 0] (union (paint red (box)) BALL))", "(array 3 [0 9 0] (union (paint red (box))))"),
        ("(offset 0.1 (union (paint red (box)) BALL))", "(offset 0.1 (union (paint red (box))))"),
        ("(difference (union (paint red (box)) BALL) (cylinder))", "(difference (union (paint red (box))) (cylinder))"),
    ] {
        let [shape, left] = [shape, left].map(|s| s.replace("BALL", ball));
        let (a, b) = (build(&shape).unwrap(), build(&left).unwrap());
        assert_eq!(steps(&a), steps(&b), "{shape}");
        assert_eq!(a.span, b.span, "{shape}");
    }
    // What gives a painted shape its form stays, painted or not.
    for shape in [
        "(difference (paint red (box)) BALL)",
        "(intersection (paint red (box :size 9)) BALL)",
        "(intersection BALL (paint red (box :size 9)))",
        "(interpolate [[0 (paint red (box))] [1 BALL]] 0.5)",
        "(align [0 1 0] BALL (paint red (box)))",
    ] {
        let shape = shape.replace("BALL", ball);
        let bare = encode(&format!("{PAINTS}(defn myshape [] {shape})")).unwrap();
        assert_eq!(build(&shape).unwrap().ops, bare.ops, "{shape}");
    }
    // Of a region without another paint around it, only what is in the region is there.
    let region = "(paint red :region (box :corners [[0 -9 -9] [9 9 9]]) (box :size 2))";
    let half = build(region).unwrap();
    assert!((half.span[0][0], half.span[1][0]) == (0.0, 1.0), "{:?}", half.span);
    let whole = build(&format!("(paint blue {region})")).unwrap();
    assert_eq!((whole.span[0][0], whole.span[1][0]), (-1.0, 1.0));
    for shape in [ball.to_owned(), format!("(difference {ball} (paint red (box)))")] {
        let error = build(&shape).unwrap_err();
        assert!(error.contains("nothing in f is painted"), "{error}");
    }
    // A slider moves what is left, also where something is left out.
    let source = format!("{PAINTS}(defn f [[r :default 1]] (union (paint red (sphere :radius r)) {ball}))");
    let mut p = encode_with(&source, "f", &[], Path::new("")).unwrap();
    p.params[0].value = 2.0;
    p.refresh().unwrap();
    assert_eq!((count(&p, SPHERE), p.span[1][0]), (1, 2.0));
}

#[test]
fn a_scatter_keeps_its_ground_if_that_is_painted() {
    let build = |shape: &str| {
        let source = format!("{PAINTS}(def copy (paint red (sphere :radius 0.01))) (defn f [] {shape})");
        encode_with(&source, "f", &[], Path::new("")).unwrap()
    };
    let paints = |p: &Program| (count(p, BOX), count(p, SPHERE));
    let scatter = |ground: &str| format!("(scatter :count 20 copy {ground})");
    assert_eq!(paints(&build(&scatter("(paint blue (box))"))), (1, 20));
    assert_eq!(paints(&build(&scatter("(box)"))), (0, 20));
    // Where the copies stand does not depend on the paint.
    let moves = |ground: &str| {
        let made = steps(&build(&scatter(ground)));
        made.into_iter().filter(|op| op[0] == TRANSLATE).collect::<Vec<_>>()
    };
    assert_eq!(moves("(paint blue (box))"), moves("(box)"));
    // A paint around it is for a ground without one.
    assert_eq!(paints(&build(&format!("(paint blue {})", scatter("(box)")))), (1, 20));
}

#[test]
fn parts_without_paint_are_no_parts() {
    let source = |crate_: &str| {
        format!(
            "(def red (material :color [1 0 0]))
            (defn slab [] (paint red (box :corners [[-9 -1 -9] [9 0 9]])))
            (defn guide [] (box :size 4))
            (defn crate [] (translate [0 0.5 0] {crate_}))
            (defn myshape [] (union (slab) (guide) (crate)))"
        )
    };
    let found = contact(super::overlaps, &source("(paint red (box :size 1.2))"), "");
    assert!(found.len() == 2 && found[1].starts_with("slab crate"), "{found:?}");
    let boxes = super::boxes(&source("(paint red (box))"), "myshape", &[], Path::new(""), "").unwrap();
    assert!(boxes.contains("crate") && !boxes.contains("guide"), "{boxes}");
    let error = super::boxes(&source("(box)"), "myshape", &[], Path::new(""), "crate").unwrap_err();
    assert!(error.contains("not painted"), "{error}");
}
