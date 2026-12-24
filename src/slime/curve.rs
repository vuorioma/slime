//! Paths of lines, arcs and Béziers, cut into points when the file is read,
//! and where copies stand along one.
use super::Result;

pub type Point = [f32; 3];

/// One piece of a path. It starts where the piece before it ends.
pub enum Segment {
    Line(Vec<Vec<f32>>),
    Arc {
        end: Vec<f32>,
        bend: Bend,
    },
    /// The control points after the first, and the end.
    Bezier(Vec<Vec<f32>>),
}

/// What tells one arc between two points from another.
pub enum Bend {
    /// In 2D: above 0 turns right on the way, below 0 left.
    Radius(f32),
    /// A point between the two ends.
    Through(Vec<f32>),
}

/// The most points that one arc or Bézier becomes.
const MAX_STEPS: f32 = 1024.0;
/// How far a line may be off its curve, as a part of the path's size.
const TOLERANCE: f32 = 0.0005;

fn map(f: impl Fn(usize) -> f32) -> Point {
    [f(0), f(1), f(2)]
}
fn sub(a: Point, b: Point) -> Point {
    map(|i| a[i] - b[i])
}
/// a, and b this many times.
fn add(a: Point, b: Point, times: f32) -> Point {
    map(|i| a[i] + b[i] * times)
}
pub fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Point, b: Point) -> Point {
    map(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        a[j] * b[k] - a[k] * b[j]
    })
}
fn length(a: Point) -> f32 {
    a[0].hypot(a[1]).hypot(a[2])
}

/// The points of a path from `start`, all of its dimension. `tolerance` is
/// how far they may be off the curves.
pub fn flatten(
    start: &[f32],
    segments: &[std::rc::Rc<Segment>],
    tolerance: Option<f32>,
) -> Result<Vec<Vec<f32>>> {
    let dim = start.len();
    let point = |v: &[f32]| -> Result<Point> {
        if v.len() != dim {
            return Err(format!(
                "the path starts at a point of {dim} numbers, and a later point has {}",
                v.len()
            ));
        }
        Ok(map(|i| v.get(i).copied().unwrap_or(0.0)))
    };
    let start = point(start)?;
    // Every point that the file names, for the size of the path.
    let mut named = vec![start];
    for segment in segments {
        let (points, through) = match &**segment {
            Segment::Line(points) | Segment::Bezier(points) => (points.as_slice(), None),
            Segment::Arc { end, bend } => (
                std::slice::from_ref(end),
                match bend {
                    Bend::Through(middle) => Some(middle),
                    Bend::Radius(_) => None,
                },
            ),
        };
        for p in points.iter().chain(through) {
            named.push(point(p)?);
        }
    }
    let side = |i: usize| {
        let all = named.iter().map(|p| p[i]);
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    let tolerance = tolerance.unwrap_or(TOLERANCE * length(map(side)));

    let mut out = vec![start];
    for segment in segments {
        let from = *out.last().unwrap();
        match &**segment {
            Segment::Line(points) => {
                for p in points {
                    out.push(point(p)?);
                }
            }
            Segment::Arc { end, bend } => {
                arc(from, point(end)?, bend, &point, tolerance, &mut out)?
            }
            Segment::Bezier(points) => {
                let mut controls = vec![from];
                for p in points {
                    controls.push(point(p)?);
                }
                bezier(&controls, tolerance, &mut out)?;
            }
        }
    }
    // A point that repeats the one before adds nothing.
    out.dedup();
    Ok(out.iter().map(|p| p[..dim].to_vec()).collect())
}

fn steps(count: f32) -> Result<usize> {
    if count.is_nan() || count > MAX_STEPS {
        return Err(format!(
            "a curve would become more than {MAX_STEPS} points. Give the path a larger :tolerance"
        ));
    }
    Ok(count.ceil().max(1.0) as usize)
}

fn arc(
    from: Point,
    to: Point,
    bend: &Bend,
    point: &dyn Fn(&[f32]) -> Result<Point>,
    tolerance: f32,
    out: &mut Vec<Point>,
) -> Result<()> {
    let chord = sub(to, from);
    let size = length(chord);
    if size == 0.0 {
        return Err("an arc cannot end where it starts. Make a circle of two arcs".into());
    }
    // The centre, and a direction as long as the radius that the arc sets
    // out in.
    let (centre, onward, angle) = match bend {
        Bend::Radius(r) => {
            let half = size / 2.0;
            // An arc of half a turn may miss by rounding.
            if r.abs() < half * 0.9999 {
                return Err(format!(
                    "an arc of radius {} cannot reach a point {size} away",
                    r.abs()
                ));
            }
            let side = r.signum();
            let high = (r * r - half * half).max(0.0).sqrt();
            let right = [chord[1] / size, -chord[0] / size, 0.0];
            let centre = add(add(from, chord, 0.5), right, side * high);
            let out = sub(from, centre);
            let onward = [out[1] * side, -out[0] * side, 0.0];
            (centre, onward, 2.0 * (half / r.abs()).min(1.0).asin())
        }
        Bend::Through(middle) => {
            let middle = point(middle)?;
            let first = sub(middle, from);
            let normal = cross(first, chord);
            let area = length(normal);
            if area <= 1e-5 * length(first) * size {
                // The three points are on a line.
                if dot(first, sub(to, middle)) <= 0.0 {
                    return Err("the arc's three points are on a line, and :through is not between the other two".into());
                }
                out.push(to);
                return Ok(());
            }
            let toward = add(
                cross(normal, first).map(|x| x * size * size),
                cross(chord, normal),
                dot(first, first),
            );
            let centre = add(from, toward, 0.5 / (area * area));
            let onward = cross(normal, sub(from, centre)).map(|x| x / area);
            let end = sub(to, centre);
            let angle = dot(end, onward).atan2(dot(end, sub(from, centre)));
            (centre, onward, angle.rem_euclid(std::f32::consts::TAU))
        }
    };
    let out_from = sub(from, centre);
    let r = length(out_from);
    let step = 2.0 * (1.0 - (tolerance / r).min(1.0)).acos();
    let count = steps(angle / step)?;
    for i in 1..count {
        let (sin, cos) = (angle * i as f32 / count as f32).sin_cos();
        out.push(add(add(centre, out_from, cos), onward, sin));
    }
    out.push(to);
    Ok(())
}

fn bezier(controls: &[Point], tolerance: f32, out: &mut Vec<Point>) -> Result<()> {
    // How far a chord is off depends on how much the control points bend.
    let degree = (controls.len() - 1) as f32;
    let bend = controls
        .windows(3)
        .map(|p| length(add(add(p[0], p[1], -2.0), p[2], 1.0)))
        .fold(0.0, f32::max);
    let count = if bend == 0.0 {
        1
    } else {
        steps((degree * (degree - 1.0) / 8.0 * bend / tolerance).sqrt())?
    };
    for i in 1..count {
        let t = i as f32 / count as f32;
        let mut points = controls.to_vec();
        while points.len() > 1 {
            points = points
                .windows(2)
                .map(|p| add(p[0], sub(p[1], p[0]), t))
                .collect();
        }
        out.push(points[0]);
    }
    out.push(*controls.last().unwrap());
    Ok(())
}

/// How many copies stand along a path.
pub enum Many {
    Count(usize),
    /// About this far apart: as near to it as lets them come out even.
    Spacing(f32),
}

/// The most copies that a path gets.
pub const MAX_COPIES: usize = 4096;

/// Places at equal distances along a line of points, and the direction of
/// the line at each. On an open line the first and the last stand on the
/// ends. On a closed one the last stops short of the first.
pub fn places(points: &[Point], many: Many) -> Result<Vec<(Point, Point)>> {
    let mut walked = vec![0.0f32];
    let mut ways = Vec::new();
    for ends in points.windows(2) {
        let way = sub(ends[1], ends[0]);
        let size = length(way);
        ways.push(way.map(|x| x / size));
        walked.push(walked.last().unwrap() + size);
    }
    let total = *walked.last().unwrap();
    let closed = points.len() > 2 && points[0] == points[points.len() - 1];
    let count = match many {
        Many::Count(count) => count,
        Many::Spacing(apart) => {
            let gaps = (total / apart).round().max(1.0).min(MAX_COPIES as f32) as usize;
            gaps + !closed as usize
        }
    };
    if !(1..=MAX_COPIES).contains(&count) {
        return Err(format!("populate makes 1 to {MAX_COPIES} copies"));
    }
    let gaps = if closed { count } else { (count - 1).max(1) };
    let last = points.len() - 1;
    let near = 1e-5 * total;
    let mut piece = 0;
    let mut out = Vec::new();
    for k in 0..count {
        let at = total * k as f32 / gaps as f32;
        while piece + 1 < last && walked[piece + 1] < at - near {
            piece += 1;
        }
        let corner = [piece, piece + 1]
            .into_iter()
            .find(|i| (walked[*i] - at).abs() <= near);
        let Some(corner) = corner else {
            let on = add(points[piece], ways[piece], at - walked[piece]);
            out.push((on, ways[piece]));
            continue;
        };
        // On a corner a copy faces halfway between the two pieces.
        let before = match corner {
            0 => closed.then(|| ways[last - 1]),
            _ => Some(ways[corner - 1]),
        };
        let after = match corner {
            _ if corner < last => Some(ways[corner]),
            _ => closed.then(|| ways[0]),
        };
        let one = after.or(before).unwrap();
        let both = add(before.unwrap_or(one), one, 1.0);
        let size = length(both);
        let way = if size > 1e-3 {
            both.map(|x| x / size)
        } else {
            one
        };
        out.push((points[corner], way));
    }
    Ok(out)
}

/// The y axis of a copy whose x follows `way`: as near to `up` as it can be.
/// Where the way runs along `up`, it is as near as it can be to the y axis
/// of the copy before.
pub fn upright(way: Point, up: Point, before: Option<Point>) -> Point {
    // One of the axes always leaves enough across the way.
    let choices = [
        Some(up),
        before,
        Some([-1.0, 0.0, 0.0]),
        Some([0.0, 1.0, 0.0]),
    ];
    let across = choices.into_iter().flatten().map(|v| {
        let v = add(v, way, -dot(v, way));
        (v, length(v))
    });
    let (v, size) = across
        .into_iter()
        .find(|(_, size)| *size > 1e-3)
        .unwrap_or(([0.0, 0.0, 1.0], 1.0));
    v.map(|x| x / size)
}

/// The angles of the ROTATE that turns x and y to these two directions.
pub fn angles(x: Point, y: Point) -> Point {
    let z = cross(x, y);
    let level = x[0].hypot(x[1]);
    if level < 1e-6 {
        // x points along z, where two of the turns are the same.
        return [(-z[1]).atan2(y[1]), (-x[2]).atan2(level), 0.0];
    }
    [y[2].atan2(z[2]), (-x[2]).atan2(level), x[1].atan2(x[0])]
}
