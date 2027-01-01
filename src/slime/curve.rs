//! Curves of lines, arcs and Béziers, cut into points when the file is read,
//! and where copies stand along one.
use super::Result;

pub type Point = [f32; 3];

/// One piece of a curve. It starts where the piece before it ends.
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
/// How far a line may be off its curve, as a part of the curve's size.
const TOLERANCE: f32 = 0.0005;

fn map(f: impl Fn(usize) -> f32) -> Point {
    [f(0), f(1), f(2)]
}
pub fn sub(a: Point, b: Point) -> Point {
    map(|i| a[i] - b[i])
}
/// a, and b this many times.
pub fn add(a: Point, b: Point, times: f32) -> Point {
    map(|i| a[i] + b[i] * times)
}
pub fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: Point, b: Point) -> Point {
    map(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        a[j] * b[k] - a[k] * b[j]
    })
}
pub fn length(a: Point) -> f32 {
    a[0].hypot(a[1]).hypot(a[2])
}

/// A corner of an outline: x, y, and how the piece that ends there bends. That
/// is the height of its arc as a part of half its chord: 0 for a line, 1 for
/// half a circle, below 0 for one that bends to the right of the way.
pub type Knot = [f32; 3];

/// The least bend that is not a line.
const STRAIGHT: f32 = 1e-5;

/// An arc by its chord: the middle, the unit vectors along it and up to the
/// arc, half its length, how far the centre is below it, and the arc's height.
struct Chord {
    middle: [f32; 2],
    along: [f32; 2],
    up: [f32; 2],
    half: f32,
    below: f32,
    height: f32,
}

fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

impl Chord {
    /// None for a line.
    fn new(a: [f32; 2], b: Knot) -> Option<Self> {
        let edge = [b[0] - a[0], b[1] - a[1]];
        let size = edge[0].hypot(edge[1]);
        if b[2] == 0.0 || size == 0.0 {
            return None;
        }
        let along = edge.map(|x| x / size);
        let bend = b[2].abs();
        let side = b[2].signum();
        Some(Self {
            middle: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            along,
            up: [-along[1] * side, along[0] * side],
            half: size / 2.0,
            below: size * (1.0 - bend * bend) / (4.0 * bend),
            height: size * bend / 2.0,
        })
    }
    /// Whether the arc has a point in this direction from its centre.
    fn faces(&self, x: f32, y: f32) -> bool {
        x.abs() * self.below <= y * self.half
    }
    /// How far a point is from the arc.
    fn away(&self, p: [f32; 2]) -> f32 {
        let from = [p[0] - self.middle[0], p[1] - self.middle[1]];
        let (x, high) = (dot2(from, self.along), dot2(from, self.up));
        let y = high + self.below;
        if !self.faces(x, y) {
            return (x.abs() - self.half).hypot(high);
        }
        let over = x * x + high * high + 2.0 * high * self.below - self.half * self.half;
        (over / (x.hypot(y) + self.below + self.height)).abs()
    }
}

/// How far the piece of an outline from `a` to `b` reaches in a direction,
/// lowest and highest.
pub fn reach(a: [f32; 2], b: Knot, way: [f32; 2]) -> [f32; 2] {
    let ends = [dot2(a, way), dot2([b[0], b[1]], way)];
    let mut found = [ends[0].min(ends[1]), ends[0].max(ends[1])];
    let size = way[0].hypot(way[1]);
    if size == 0.0 {
        return found;
    }
    if let Some(arc) = Chord::new(a, b) {
        for sign in [-1.0, 1.0] {
            let unit = way.map(|x| sign * x / size);
            let (x, y) = (dot2(unit, arc.along), dot2(unit, arc.up));
            if arc.faces(x, y) {
                // The centre and the radius, without the difference of the
                // two that a flat arc would lose.
                let more = arc.height + arc.below * x * x / (1.0 + y);
                let far = dot2(arc.middle, way) + sign * size * more;
                found = [found[0].min(far), found[1].max(far)];
            }
        }
    }
    found
}

/// No less than how far from the origin the piece of an outline from `a` to
/// `b` goes.
pub fn farthest(a: [f32; 2], b: Knot) -> f32 {
    let far = a[0].hypot(a[1]).max(b[0].hypot(b[1]));
    let height = b[2].abs() * (b[0] - a[0]).hypot(b[1] - a[1]) / 2.0;
    far + height
}

/// The bend of the arc from `a` to `b` that sets out in the direction `way`.
fn bend(a: [f32; 2], b: [f32; 2], way: [f32; 2]) -> f32 {
    let chord = [b[0] - a[0], b[1] - a[1]];
    let turn = cross2(way, chord).atan2(dot2(way, chord));
    // This one sets out to one side and bends to the other.
    let bend = -(turn / 2.0).tan();
    if bend.abs() < STRAIGHT {
        0.0
    } else {
        bend
    }
}

/// The corners of a 2D curve, with its arcs as they are and each Bézier as a
/// few arcs that go on in each other's direction. The curve must have gone
/// through `flatten`, which finds what is wrong with it.
pub fn knots(
    start: &[f32],
    segments: &[std::rc::Rc<Segment>],
    tolerance: Option<f32>,
) -> Result<Vec<Knot>> {
    let flat = |p: &[f32]| [p[0], p[1]];
    let mut named = vec![flat(start)];
    for segment in segments {
        match &**segment {
            Segment::Line(points) | Segment::Bezier(points) => {
                named.extend(points.iter().map(|p| flat(p)))
            }
            Segment::Arc { end, bend } => {
                named.push(flat(end));
                if let Bend::Through(middle) = bend {
                    named.push(flat(middle));
                }
            }
        }
    }
    let side = |i: usize| {
        let all = named.iter().map(|p| p[i]);
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    let tolerance = tolerance.unwrap_or(TOLERANCE * side(0).hypot(side(1)));

    let mut out: Vec<Knot> = vec![[start[0], start[1], 0.0]];
    for segment in segments {
        let last = *out.last().unwrap();
        let from = [last[0], last[1]];
        match &**segment {
            Segment::Line(points) => out.extend(points.iter().map(|p| [p[0], p[1], 0.0])),
            Segment::Arc { end, bend } => {
                let point = |v: &[f32]| -> Result<Point> { Ok([v[0], v[1], 0.0]) };
                let to = [end[0], end[1], 0.0];
                let Some(arc) = circle([from[0], from[1], 0.0], to, bend, &point)? else {
                    out.push(to);
                    continue;
                };
                let right = cross(arc.out, arc.onward)[2] < 0.0;
                let pieces = if arc.angle > 1.0001 * std::f32::consts::PI {
                    2
                } else {
                    1
                };
                let bend = (arc.angle / (4 * pieces) as f32).tan().min(1.0);
                let bend = match bend {
                    b if b < STRAIGHT => 0.0,
                    b if right => b,
                    b => -b,
                };
                if pieces == 2 {
                    let middle = arc.at(arc.angle / 2.0);
                    out.push([middle[0], middle[1], bend]);
                }
                out.push([to[0], to[1], bend]);
            }
            Segment::Bezier(points) => {
                let mut controls = vec![from];
                controls.extend(points.iter().map(|p| flat(p)));
                arcs(&controls, [0.0, 1.0], tolerance, 0, &mut out);
            }
        }
    }
    // A corner that repeats the one before adds nothing.
    out.dedup_by(|b, a| a[0] == b[0] && a[1] == b[1]);
    Ok(out)
}

/// Where a Bézier is at t, and the direction it goes there.
fn on_bezier(controls: &[[f32; 2]], t: f32) -> ([f32; 2], [f32; 2]) {
    let mut points = controls.to_vec();
    let mut way = [0.0; 2];
    while points.len() > 1 {
        let last = points.len() - 1;
        way = [0, 1].map(|i| points[last][i] - points[0][i]);
        points = points
            .windows(2)
            .map(|p| [0, 1].map(|i| p[0][i] + (p[1][i] - p[0][i]) * t))
            .collect();
    }
    (points[0], way)
}

/// The most times that a Bézier is cut in half.
const MAX_HALVES: u32 = 9;

/// Adds the part of a Bézier between two t's, as a line or two arcs if they
/// are near enough to it, or else as its two halves.
fn arcs(controls: &[[f32; 2]], t: [f32; 2], tolerance: f32, halves: u32, out: &mut Vec<Knot>) {
    let last = *out.last().unwrap();
    let a = [last[0], last[1]];
    let at = |s: f32| on_bezier(controls, t[0] + (t[1] - t[0]) * s);
    let b = at(1.0).0;
    let chord = [b[0] - a[0], b[1] - a[1]];
    let size = chord[0].hypot(chord[1]);
    let near = |pieces: &[Knot], tolerance: f32| {
        (1..16).all(|i| {
            let p = at(i as f32 / 16.0).0;
            let mut from = a;
            pieces.iter().any(|to| {
                let away = match Chord::new(from, *to) {
                    Some(arc) => arc.away(p),
                    None => {
                        let edge = [to[0] - from[0], to[1] - from[1]];
                        let rel = [p[0] - from[0], p[1] - from[1]];
                        let along = dot2(rel, edge) / dot2(edge, edge).max(f32::MIN_POSITIVE);
                        let along = along.clamp(0.0, 1.0);
                        (rel[0] - edge[0] * along).hypot(rel[1] - edge[1] * along)
                    }
                };
                from = [to[0], to[1]];
                away <= tolerance
            })
        })
    };
    let straight = [b[0], b[1], 0.0];
    if halves == MAX_HALVES || near(&[straight], 1e-6 * size) {
        out.push(straight);
        return;
    }
    // The directions at the ends. At a control point that repeats, the one a
    // little farther on.
    let way = |s: f32, inward: f32| {
        let unit = |v: [f32; 2]| {
            let size = v[0].hypot(v[1]);
            (size > 1e-12).then(|| v.map(|x| x / size))
        };
        unit(at(s).1).or_else(|| unit(at(s + inward).1))
    };
    if let (Some(u), Some(v)) = (way(0.0, 1e-3), way(1.0, -1e-3)) {
        // Two arcs that meet in one direction, each as far from its end
        // along the direction there.
        let both = dot2(chord, [u[0] + v[0], u[1] + v[1]]);
        let turned = 2.0 * (1.0 - dot2(u, v)).max(0.0);
        let far = size * size / (both + (both * both + turned * size * size).sqrt());
        let middle = [0, 1].map(|i| (a[i] + b[i] + (u[i] - v[i]) * far) / 2.0);
        // The second arc, backwards, sets out against the way at its end.
        let first = bend(a, middle, u);
        let second = -bend(b, middle, v.map(|x| -x));
        let pieces = [[middle[0], middle[1], first], [b[0], b[1], second]];
        let fine = far.is_finite() && first.abs() <= 1.0 && second.abs() <= 1.0;
        if fine && near(&pieces, tolerance) {
            out.extend(pieces);
            return;
        }
    }
    let half = (t[0] + t[1]) / 2.0;
    arcs(controls, [t[0], half], tolerance, halves + 1, out);
    arcs(controls, [half, t[1]], tolerance, halves + 1, out);
}

/// How far lines and arcs may be off a curve that has no tolerance of its own.
/// The curve must have gone through `flatten`.
pub fn fine(start: &[f32], segments: &[std::rc::Rc<Segment>]) -> f32 {
    let mut named = vec![start];
    for segment in segments {
        match &**segment {
            Segment::Line(points) | Segment::Bezier(points) => {
                named.extend(points.iter().map(Vec::as_slice))
            }
            Segment::Arc { end, bend } => {
                named.push(end);
                if let Bend::Through(middle) = bend {
                    named.push(middle);
                }
            }
        }
    }
    let side = |i: usize| {
        let all = named.iter().map(|p| p.get(i).copied().unwrap_or(0.0));
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    TOLERANCE * length(map(side))
}

/// The points of a curve from `start`, all of its dimension. `tolerance` is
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
                "the curve starts at a point of {dim} numbers, and a later point has {}",
                v.len()
            ));
        }
        Ok(map(|i| v.get(i).copied().unwrap_or(0.0)))
    };
    let start = point(start)?;
    // Every point that the file names, for the size of the curve.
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
            "a curve would become more than {MAX_STEPS} points. Give it a larger :tolerance"
        ));
    }
    Ok(count.ceil().max(1.0) as usize)
}

/// An arc by its centre, the way from there to its start, the direction it
/// sets out in, as long as the radius, and how far it turns.
pub struct Circle {
    centre: Point,
    pub out: Point,
    pub onward: Point,
    pub angle: f32,
}

impl Circle {
    pub fn at(&self, angle: f32) -> Point {
        let (sin, cos) = angle.sin_cos();
        add(add(self.centre, self.out, cos), self.onward, sin)
    }
}

/// The circle of an arc, or None for one that is a line.
pub fn circle(
    from: Point,
    to: Point,
    bend: &Bend,
    point: &dyn Fn(&[f32]) -> Result<Point>,
) -> Result<Option<Circle>> {
    let chord = sub(to, from);
    let size = length(chord);
    if size == 0.0 {
        return Err("an arc cannot end where it starts. Make a circle of two arcs".into());
    }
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
                return Ok(None);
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
    Ok(Some(Circle {
        centre,
        out: sub(from, centre),
        onward,
        angle,
    }))
}

fn arc(
    from: Point,
    to: Point,
    bend: &Bend,
    point: &dyn Fn(&[f32]) -> Result<Point>,
    tolerance: f32,
    out: &mut Vec<Point>,
) -> Result<()> {
    if let Some(arc) = circle(from, to, bend, point)? {
        let step = 4.0 * (tolerance / length(arc.out) / 2.0).min(0.5).sqrt().asin();
        let count = steps(arc.angle / step)?;
        out.extend((1..count).map(|i| arc.at(arc.angle * i as f32 / count as f32)));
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

/// The control points of the Béziers that make a smooth curve through points,
/// each without its start. Points on a circle give that circle, very nearly.
/// A curve that ends where it starts is smooth there too.
pub fn through(points: &[Vec<f32>]) -> Result<Vec<Vec<Vec<f32>>>> {
    let mix = |a: &[f32], x: f32, b: &[f32], y: f32| -> Vec<f32> {
        a.iter().zip(b).map(|(a, b)| a * x + b * y).collect()
    };
    let along = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    // From each point to the next: how far, and the direction.
    let mut chords: Vec<(f32, Vec<f32>)> = Vec::new();
    for ends in points.windows(2) {
        let chord = mix(&ends[1], 1.0, &ends[0], -1.0);
        let size = along(&chord, &chord).sqrt();
        chords.push((size, chord.iter().map(|x| x / size).collect()));
    }
    // Where two chords meet, the direction of the circle through their ends.
    let between = |a: &(f32, Vec<f32>), b: &(f32, Vec<f32>)| {
        let way = mix(&a.1, b.0 / (a.0 + b.0), &b.1, a.0 / (a.0 + b.0));
        let size = along(&way, &way).sqrt();
        if size < 1e-4 {
            // It turns straight back, so there is no such circle.
            return b.1.clone();
        }
        way.iter().map(|x| x / size).collect()
    };
    let (Some(first), Some(last)) = (chords.first(), chords.last()) else {
        return Err("path needs at least two different points".into());
    };
    let mut ways: Vec<Vec<f32>> = chords.windows(2).map(|p| between(&p[0], &p[1])).collect();
    let (start, end) = if points.len() > 3 && points.first() == points.last() {
        let way = between(last, first);
        (way.clone(), way)
    } else {
        // The same circle goes on to the end, as steep to the chord there.
        let on = |chord: &[f32], inner: Option<&Vec<f32>>| match inner {
            Some(inner) => mix(chord, 2.0 * along(chord, inner), inner, -1.0),
            None => chord.to_vec(),
        };
        (on(&first.1, ways.first()), on(&last.1, ways.last()))
    };
    ways.insert(0, start);
    ways.push(end);
    let controls = chords.iter().enumerate().map(|(i, (size, chord))| {
        // How far a Bézier reaches out for an arc that sets out at this angle
        // to its chord. Past a right angle it would only make a loop.
        let reach = |way: &[f32]| size / (1.5 * (1.0 + along(way, chord).max(0.0)));
        let (a, b) = (&ways[i], &ways[i + 1]);
        vec![
            mix(&points[i], 1.0, a, reach(a)),
            mix(&points[i + 1], 1.0, b, -reach(b)),
            points[i + 1].clone(),
        ]
    });
    Ok(controls.collect())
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

/// How wide the profile of a sweep is at each point of its path, from 1 at the
/// start evenly to `end`.
pub fn widths(points: &[Point], end: f32) -> Vec<f32> {
    let mut walked = vec![0.0f32];
    for ends in points.windows(2) {
        walked.push(walked.last().unwrap() + length(sub(ends[1], ends[0])));
    }
    let total = walked[walked.len() - 1];
    let at = |far: &f32| 1.0 + (end - 1.0) * far / total;
    walked.iter().map(at).collect()
}

/// How far the mitre between two pieces leans, as a tangent.
fn lean(a: Point, b: Point) -> f32 {
    let cosine = dot(a, b) / (length(a) * length(b));
    ((1.0 - cosine).max(0.0) / (1.0 + cosine).max(1e-4)).sqrt()
}

/// The planes at the two ends of a path: what to multiply x, y, z and 1 with for how
/// far a point is beyond it. Then up to which place along the path the first
/// counts, and from which the last. Farther in, a profile with this reach is all
/// more than `deep` behind the plane, and the path can even come back to it.
/// Also returns how much the path turns until there, as a sine.
pub fn ends(
    points: &[Point],
    widths: &[f32],
    extent: f32,
    deep: f32,
) -> ([[f32; 4]; 3], f32) {
    let reach = extent * widths.iter().fold(0.0, |a: f32, b| a.max(*b));
    let one = |points: &mut dyn Iterator<Item = &Point>| {
        let mut from = *points.next().unwrap();
        let (start, mut first) = (from, None);
        let (mut walked, mut most) = (0.0f32, 0.0f32);
        for to in points {
            let way = sub(*to, from);
            let size = length(way);
            let way = way.map(|x| x / size);
            let first = *first.get_or_insert(way);
            let cosine = dot(way, first).min(1.0);
            if cosine < 1e-3 {
                return [walked, 1.0];
            }
            let sine = (1.0 - cosine * cosine).sqrt();
            most = most.max(sine);
            let left = (deep + reach * sine - dot(sub(from, start), first)) / cosine;
            if left <= size {
                return [walked + left.max(0.0), most];
            }
            walked += size;
            from = *to;
        }
        [walked, most]
    };
    let (a, b) = (one(&mut points.iter()), one(&mut points.iter().rev()));
    let plane = |end: Point, before: Point| {
        let way = sub(end, before);
        let way = way.map(|x| x / length(way));
        [way[0], way[1], way[2], -dot(way, end)]
    };
    let last = points.len() - 1;
    let long: f32 = points.windows(2).map(|p| length(sub(p[1], p[0]))).sum();
    let places = [a[0], long - b[0], 0.0, 0.0];
    let planes = [plane(points[0], points[1]), plane(points[last], points[last - 1])];
    ([planes[0], planes[1], places], a[1].max(b[1]))
}

/// How fast the distance to a tapered sweep grows at most, where 1 is right:
/// as it is, and once each piece is corrected for its own slope.
/// `widths` says how wide the profile is at each point and `extent` is its
/// reach where that is 1. The inside of a bend is shorter than the path, so the
/// width changes faster there.
pub fn slant(points: &[Point], widths: &[f32], extent: f32) -> [f32; 2] {
    let ways: Vec<Point> = points.windows(2).map(|p| sub(p[1], p[0])).collect();
    let mut most = [1.0f32; 2];
    for (i, way) in ways.iter().enumerate() {
        let size = length(*way);
        let before = if i > 0 { lean(ways[i - 1], *way) } else { 0.0 };
        let after = ways.get(i + 1).map_or(0.0, |next| lean(*way, *next));
        let wide = extent * widths[i].max(widths[i + 1]);
        // A bend tighter than the profile is wide has no inside to speak of.
        let inside = (size - wide * (before + after)).max(0.25 * size);
        let steep = extent * (widths[i + 1] - widths[i]).abs() / inside;
        let grows = steep.hypot(1.0 + steep * before.max(after));
        let straight = (extent * (widths[i + 1] - widths[i]) / size).hypot(1.0);
        most = [most[0].max(grows), most[1].max(grows / straight)];
    }
    most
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

/// A direction across `way`, turned around it by an angle, from y toward z
/// where the way is x.
pub fn around(across: Point, way: Point, angle: f32) -> Point {
    let (sin, cos) = angle.sin_cos();
    add(across.map(|x| x * cos), cross(way, across), sin)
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
