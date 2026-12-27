//! Moves one point of a chain to a target, and bends the chain to follow.
//! All its bends open or close by one shared factor until the point is as far
//! from the start as the target is, and then the chain turns the short way to
//! face it. With one number to find there is nothing to jump between when the
//! target moves a little.
use super::Result;

type Vector = [f64; 3];

/// How many steps the search for the factor takes, from the bends as they are
/// to a straight chain or to one that is folded flat.
const STRIDES: usize = 64;

fn add(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|i| a[i] + b[i])
}
fn sub(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|i| a[i] - b[i])
}
fn times(a: Vector, x: f64) -> Vector {
    a.map(|a| a * x)
}
fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn length(a: Vector) -> f64 {
    dot(a, a).sqrt()
}

/// v turned about a unit axis, by the angle with this sine and cosine.
fn spin(v: Vector, axis: Vector, (sin, cos): (f64, f64)) -> Vector {
    let along = times(axis, dot(axis, v) * (1.0 - cos));
    add(add(times(v, cos), times(cross(axis, v), sin)), along)
}

/// The turn from the way of one bone to the way of the next: a unit axis and
/// an angle. Bones in line have no axis, and stay in line.
fn bend(a: Vector, b: Vector) -> (Vector, f64) {
    let across = cross(a, b);
    let sin = length(across);
    if sin <= 1e-6 * length(a) * length(b) {
        return ([0.0; 3], 0.0);
    }
    (times(across, 1.0 / sin), sin.atan2(dot(a, b)))
}

/// Where the joints are, from the first one, when every bend is this many
/// times as large.
fn bent(bones: &[Vector], bends: &[(Vector, f64)], factor: f64) -> Vec<Vector> {
    // Where the bends so far have taken each axis.
    let mut frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut at = [0.0; 3];
    let mut joints = vec![at];
    for (i, bone) in bones.iter().enumerate() {
        let place = |v: Vector| (0..3).fold([0.0; 3], |sum, k| add(sum, times(frame[k], v[k])));
        at = add(at, place(*bone));
        joints.push(at);
        if let Some((axis, angle)) = bends.get(i) {
            let axis = place(*axis);
            frame = frame.map(|v| spin(v, axis, (angle * (factor - 1.0)).sin_cos()));
        }
    }
    joints
}

/// The factor nearest to 1 that puts the last joint this far from the first,
/// or else the one that comes closest to that.
fn factor(far: f64, bones: &[Vector], bends: &[(Vector, f64)]) -> f64 {
    let off = |x: f64| length(*bent(bones, bends, x).last().unwrap()) - far;
    let now = off(1.0);
    if now == 0.0 {
        return 1.0;
    }
    let sharpest = bends
        .iter()
        .fold(0.0_f64, |most, (_, angle)| most.max(*angle));
    let end = if now < 0.0 || sharpest == 0.0 {
        0.0
    } else {
        std::f64::consts::PI / sharpest
    };
    // Below 0 is past the target, whichever way it goes.
    let past = |x: f64| off(x) * now.signum();
    let at = |i: usize| 1.0 + (end - 1.0) * i as f64 / STRIDES as f64;
    let halve = |mut near: f64, mut beyond: f64| {
        for _ in 0..50 {
            let middle = (near + beyond) / 2.0;
            if past(middle) > 0.0 {
                near = middle;
            } else {
                beyond = middle;
            }
        }
        (near + beyond) / 2.0
    };
    let (mut best, mut least) = (0, now.abs());
    for i in 1..=STRIDES {
        let left = past(at(i));
        if left <= 0.0 {
            return halve(at(i - 1), at(i));
        }
        if left < least {
            (best, least) = (i, left);
        }
    }
    // Out of reach, unless it is between two strides.
    let (mut a, mut b) = (at(best.saturating_sub(1)), at((best + 1).min(STRIDES)));
    for _ in 0..80 {
        let (c, d) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if past(c) < past(d) {
            b = d;
        } else {
            a = c;
        }
    }
    let closest = (a + b) / 2.0;
    if past(closest) < 0.0 {
        return halve(at(best.saturating_sub(1)), closest);
    }
    closest
}

/// The points with the one at `index` moved to the target. The first stays,
/// the distances between neighbours stay, and the points after `index` move
/// along with it.
pub fn reach(target: Vector, index: usize, points: &[Vector]) -> Result<Vec<Vector>> {
    let start = points[0];
    let bones: Vec<Vector> = points[..=index]
        .windows(2)
        .map(|pair| sub(pair[1], pair[0]))
        .collect();
    let bends: Vec<_> = bones
        .windows(2)
        .map(|pair| bend(pair[0], pair[1]))
        .collect();
    let way = sub(target, start);
    let far = length(way);
    let now = length(sub(points[index], start));
    let straight = bends.iter().all(|(_, angle)| *angle == 0.0);
    if straight && index > 1 && far < now * (1.0 - 1e-6) {
        return Err(
            "reach cannot fold points that are in a straight line. Move one a little to the side \
             that it should bend to"
                .into(),
        );
    }
    let joints = bent(&bones, &bends, factor(far, &bones, &bends));
    let end = joints[index];
    // The turn that takes the end to the target. Straight back, any axis
    // across is as good, and the first bend's keeps a flat chain in its plane.
    let (axis, turn) = if far == 0.0 || length(end) == 0.0 {
        ([0.0; 3], (0.0, 1.0))
    } else {
        let size = far * length(end);
        let across = times(cross(end, way), 1.0 / size);
        let (sin, cos) = (length(across), dot(end, way) / size);
        if sin > 1e-9 {
            (times(across, 1.0 / sin), (sin, cos))
        } else if cos > 0.0 {
            ([0.0; 3], (0.0, 1.0))
        } else {
            let unit = times(end, 1.0 / length(end));
            let sides = bends.iter().map(|(axis, _)| *axis);
            let axis = sides
                .chain([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]])
                .map(|axis| sub(axis, times(unit, dot(unit, axis))))
                .find(|axis| length(*axis) > 0.1)
                .unwrap();
            (times(axis, 1.0 / length(axis)), (0.0, -1.0))
        }
    };
    let mut moved: Vec<Vector> = joints
        .iter()
        .map(|joint| add(start, spin(*joint, axis, turn)))
        .collect();
    let shift = sub(moved[index], points[index]);
    moved.extend(points[index + 1..].iter().map(|p| add(*p, shift)));
    Ok(moved)
}
