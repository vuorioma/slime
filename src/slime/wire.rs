//! A wire: what a ball leaves behind that rolls along a curve while its size
//! changes. The curve becomes arcs that go on in each other's direction, and
//! along each one the radius is a parabola, so nothing is cut into straight
//! pieces. wire.wgsl measures the same: change both together.
use super::curve::{self, add, dot, length, sub, Point, Segment};
use super::{Instruction, Result, WIRE};
use std::rc::Rc;

/// The most that an arc turns while the radius changes, and what its steepness
/// may change by. Then the ball that is nearest to a sample is easy to find.
const TURN: f32 = 1.0;
const BEND: f32 = 0.5;
/// The most that any arc turns.
const MOST_TURN: f32 = 3.0;
/// Pieces shorter than this part of the wire get lost in rounding.
const APART: f32 = 1e-3;

/// An arc from `from`, setting out in the direction `way`.
#[derive(Clone, Copy)]
pub struct Arc {
    from: Point,
    way: Point,
    size: f32,
    /// The direction of its centre, or zero for a line, and how fast it turns.
    inward: Point,
    turning: f32,
}

impl Arc {
    pub fn new(from: Point, way: Point, to: Point) -> Self {
        let chord = sub(to, from);
        let across = add(chord, way, -dot(chord, way));
        let half = length(across).atan2(dot(chord, way));
        let straight = if half < 1e-6 { 1.0 } else { half / half.sin() };
        Self::sized(from, way, length(chord) * straight, to)
    }
    /// The same, when its length is known.
    fn sized(from: Point, way: Point, size: f32, to: Point) -> Self {
        let chord = sub(to, from);
        let across = add(chord, way, -dot(chord, way));
        let bend = across.map(|x| 2.0 * x / dot(chord, chord));
        let turning = length(bend);
        let bent = turning * size > 1e-5;
        Self {
            from,
            way,
            size,
            inward: if bent {
                bend.map(|x| x / turning)
            } else {
                [0.0; 3]
            },
            // A line turns a little too, so that nothing divides by zero.
            turning: if bent { turning } else { 1e-6 / size },
        }
    }
    fn turn(&self) -> f32 {
        self.turning * self.size
    }
    fn at(&self, s: f32) -> Point {
        let half = self.turning * s / 2.0;
        let chord = 2.0 * half.sin() / self.turning;
        let on = add(self.from, self.way, chord * half.cos());
        add(on, self.inward, chord * half.sin())
    }
    fn way_at(&self, s: f32) -> Point {
        let (sin, cos) = (self.turning * s).sin_cos();
        let way = add(self.way.map(|x| x * cos), self.inward, sin);
        let size = length(way);
        way.map(|x| x / size)
    }
    /// The part between two lengths along it.
    fn part(&self, from: f32, to: f32) -> Self {
        Self::sized(self.at(from), self.way_at(from), to - from, self.at(to))
    }
    fn seen(&self, p: Point) -> Seen {
        let v = sub(p, self.from);
        let x = dot(v, self.way);
        let rest = add(v, self.way, -x);
        let y = dot(rest, self.inward);
        let side = add(rest, self.inward, -y);
        let (sin, cos) = (self.turning * x, 1.0 - self.turning * y);
        let near = sin.hypot(cos);
        let off = (2.0 * y - self.turning * (x * x + y * y)) / (1.0 + near);
        let mut angle = sin.atan2(cos);
        if angle < self.turn() / 2.0 - std::f32::consts::PI {
            angle += std::f32::consts::TAU;
        }
        Seen {
            at: angle / self.turning,
            near,
            off: off * off + dot(side, side),
            turning: self.turning,
        }
    }
}

/// A sample as an arc sees it: where the nearest point of its circle is, the
/// square of how far, and how far from the centre, where 1 is on the circle.
struct Seen {
    at: f32,
    near: f32,
    off: f32,
    turning: f32,
}

impl Seen {
    /// How far a point of the arc is, how fast that grows on the way, and how
    /// fast this grows.
    fn away(&self, s: f32) -> [f32; 3] {
        let half = self.turning * (s - self.at) / 2.0;
        let chord = 2.0 * half.sin() / self.turning;
        let away = (self.off + self.near * chord * chord).sqrt().max(1e-12);
        let grows = self.near * chord * half.cos() / away;
        let more = (self.near * (2.0 * half).cos() - grows * grows) / away;
        [away, grows, more]
    }
}

/// An arc and the radius on it: at its start, how fast that grows there, and
/// how fast this grows, halved.
struct Piece {
    arc: Arc,
    radius: [f32; 3],
}

impl Piece {
    fn new(records: &[[f32; 4]]) -> Self {
        let [a, way, b] = [records[0], records[1], records[2]];
        let point = |r: [f32; 4]| [r[0], r[1], r[2]];
        let size = length(point(way));
        let bend = ((b[3] - a[3]) / size - way[3]) / size;
        Self {
            arc: Arc::sized(point(a), point(way).map(|x| x / size), size, point(b)),
            radius: [a[3], way[3], bend],
        }
    }
    fn radius(&self, s: f32) -> f32 {
        self.radius[0] + s * (self.radius[1] + s * self.radius[2])
    }
    /// The distance to the nearest ball, or a little less.
    fn distance(&self, p: Point) -> f32 {
        let seen = self.arc.seen(p);
        let size = self.arc.size;
        let mut s = seen.at.clamp(0.0, size);
        let [_, steep, bend] = self.radius;
        if steep == 0.0 && bend * size == 0.0 {
            return seen.away(s)[0] - self.radius[0];
        }
        // Between the ends there is at most one ball that is nearer than its
        // neighbours. A cone knows where, and here that is a good guess.
        let m = steep + 2.0 * bend * s;
        let lean = (seen.near * (seen.near - m * m)).max(1e-3).sqrt();
        s = (seen.at + m * seen.off.sqrt() / lean).clamp(0.0, size);
        let mut found = [0.0; 3];
        for round in 0..3 {
            let [away, grows, more] = seen.away(s);
            found = [
                away - self.radius(s),
                grows - steep - 2.0 * bend * s,
                more - 2.0 * bend,
            ];
            if round < 2 {
                let [_, slope, curve] = found;
                s = match curve > 0.0 {
                    true => (s - slope / curve).clamp(0.0, size),
                    false if slope > 0.0 => 0.0,
                    false => size,
                };
            }
        }
        // No ball is nearer than this one by more than the slope allows.
        let [here, slope, curve] = found;
        let room = if slope > 0.0 { s } else { size - s };
        let mut less = slope.abs() * room;
        if curve > 0.0 {
            less = less.min(slope * slope / curve);
        }
        let ends = [0.0, size].map(|s| seen.away(s)[0] - self.radius(s));
        (here - less).min(ends[0]).min(ends[1])
    }
}

fn numbers(records: &[Instruction]) -> Vec<[f32; 4]> {
    records.iter().map(|r| r.map(f32::from_bits)).collect()
}

/// The distance to a wire, which are the records after a WIRE.
pub fn distance(p: Point, records: &[Instruction]) -> f32 {
    let pieces = records.windows(3).step_by(2);
    let away = pieces.map(|three| Piece::new(&numbers(three)).distance(p));
    away.fold(f32::MAX, f32::min)
}

/// Balls such that a box around all of them holds the wire.
pub fn balls(records: &[Instruction]) -> Vec<(Point, f32)> {
    let mut out = Vec::new();
    for three in records.windows(3).step_by(2) {
        let piece = Piece::new(&numbers(three));
        let count = if piece.arc.inward == [0.0; 3] && piece.radius[2] == 0.0 {
            1
        } else {
            8
        };
        let step = piece.arc.size / count as f32;
        // What the arc and the radius do between two of them.
        let turning = if count == 1 { 0.0 } else { piece.arc.turning };
        let more = step * step * (turning / 8.0 + piece.radius[2].abs() / 4.0);
        out.extend((0..=count).map(|i| {
            let s = step * i as f32;
            (piece.arc.at(s), piece.radius(s).max(0.0) + more)
        }));
    }
    out
}

/// The arcs of a curve that has gone through `flatten`.
pub fn arcs(start: &[f32], segments: &[Rc<Segment>], tolerance: Option<f32>) -> Result<Vec<Arc>> {
    let point = |v: &[f32]| -> Result<Point> {
        v.try_into()
            .map_err(|_| String::from("a wire follows a 3D curve, with points [x y z]"))
    };
    let mut from = point(start)?;
    let tolerance = match tolerance {
        Some(tolerance) => tolerance,
        None => curve::fine(start, segments),
    };
    let mut out = Vec::new();
    for segment in segments {
        match &**segment {
            Segment::Line(points) => {
                for to in points {
                    let to = point(to)?;
                    out.extend(line(from, to));
                    from = to;
                }
            }
            Segment::Arc { end, bend } => {
                let to = point(end)?;
                match curve::circle(from, to, bend, &point)? {
                    Some(circle) => out.extend(turned(from, &circle, to)),
                    None => out.extend(line(from, to)),
                }
                from = to;
            }
            Segment::Bezier(points) => {
                let mut controls = vec![from];
                for p in points {
                    controls.push(point(p)?);
                }
                follow(&controls, [0.0, 1.0], tolerance, 0, &mut from, &mut out);
            }
        }
    }
    if out.is_empty() {
        return Err("a wire needs at least two different points".into());
    }
    Ok(out)
}

fn line(from: Point, to: Point) -> Option<Arc> {
    let way = sub(to, from);
    let size = length(way);
    (size > 0.0).then(|| Arc::sized(from, way.map(|x| x / size), size, to))
}

fn turned(from: Point, circle: &curve::Circle, to: Point) -> Vec<Arc> {
    let count = (circle.angle / MOST_TURN).ceil().max(1.0) as usize;
    let part = circle.angle / count as f32;
    let radius = length(circle.out);
    let one = |i: usize| {
        let (sin, cos) = (part * i as f32).sin_cos();
        let way = add(circle.onward.map(|x| x * cos), circle.out, -sin);
        let size = length(way);
        let start = if i == 0 {
            from
        } else {
            circle.at(part * i as f32)
        };
        let end = if i + 1 == count {
            to
        } else {
            circle.at(part * (i + 1) as f32)
        };
        Arc::sized(start, way.map(|x| x / size), part * radius, end)
    };
    (0..count).map(one).collect()
}

/// Where a Bézier is at t, and the direction it goes there.
fn on_bezier<const N: usize>(controls: &[[f32; N]], t: f32) -> ([f32; N], [f32; N]) {
    let mut points = controls.to_vec();
    let mut way = [0.0; N];
    while points.len() > 1 {
        let last = points.len() - 1;
        way = std::array::from_fn(|i| points[last][i] - points[0][i]);
        points = points
            .windows(2)
            .map(|p| std::array::from_fn(|i| p[0][i] + (p[1][i] - p[0][i]) * t))
            .collect();
    }
    (points[0], way)
}

/// The most times that a curve is cut in half.
const MAX_HALVES: u32 = 9;

/// Adds the part of a Bézier between two t's as two arcs, if they are near
/// enough to it, or else as its two halves.
fn follow(
    controls: &[Point],
    t: [f32; 2],
    tolerance: f32,
    halves: u32,
    from: &mut Point,
    out: &mut Vec<Arc>,
) {
    let at = |s: f32| on_bezier(controls, t[0] + (t[1] - t[0]) * s);
    let (a, b) = (*from, at(1.0).0);
    // At a control point that repeats, the direction a little farther on.
    let way = |s: f32, inward: f32| {
        let unit = |v: Point| {
            let size = length(v);
            (size > 1e-12).then(|| v.map(|x| x / size))
        };
        unit(at(s).1).or_else(|| unit(at(s + inward).1))
    };
    let chord = sub(b, a);
    let size = dot(chord, chord);
    if let (Some(u), Some(v)) = (way(0.0, 1e-3), way(1.0, -1e-3)) {
        // Two arcs that meet in one direction, each as far from its end along
        // the direction there.
        let both = dot(chord, add(u, v, 1.0));
        let turned = 2.0 * (1.0 - dot(u, v)).max(0.0);
        let far = size / (both + (both * both + turned * size).sqrt());
        let middle = add(add(a, b, 1.0), sub(u, v), far).map(|x| x / 2.0);
        let ahead = dot(sub(middle, a), u) > 0.0 && dot(sub(b, middle), v) > 0.0;
        if far.is_finite() && ahead && size > 0.0 {
            let first = Arc::new(a, u, middle);
            let second = Arc::new(middle, first.way_at(first.size), b);
            let pieces = [first, second];
            let away = |arc: &Arc, p: Point| {
                let seen = arc.seen(p);
                seen.away(seen.at.clamp(0.0, arc.size))[0]
            };
            let near = (1..16).all(|i| {
                let p = at(i as f32 / 16.0).0;
                pieces.iter().any(|arc| away(arc, p) <= tolerance)
            });
            // An arc that turns too far would need to be cut.
            if near && pieces.iter().all(|arc| arc.turn() < MOST_TURN) {
                out.extend(pieces);
                *from = b;
                return;
            }
        }
    }
    if halves == MAX_HALVES {
        out.extend(line(a, b));
        *from = b;
        return;
    }
    let half = (t[0] + t[1]) / 2.0;
    follow(controls, [t[0], half], tolerance, halves + 1, from, out);
    follow(controls, [half, t[1]], tolerance, halves + 1, from, out);
}

/// The radius from one part of the way on: where that starts, the radius
/// there, how fast it grows, and how fast this grows, halved.
#[derive(Clone, Copy)]
pub struct Stop([f32; 4]);

impl Stop {
    pub fn even(radius: f32) -> Self {
        Self([0.0, radius, 0.0, 0.0])
    }
    pub fn is_one(&self) -> bool {
        self.0[1..] == [1.0, 0.0, 0.0]
    }
    fn at(&self, x: f32) -> f32 {
        let [from, radius, slope, bend] = self.0;
        let x = x - from;
        radius + x * (slope + x * bend)
    }
    fn slope(&self, x: f32) -> f32 {
        self.0[2] + 2.0 * self.0[3] * (x - self.0[0])
    }
}

/// The radius at a part of the way.
pub fn radius(stops: &[Stop], at: f32) -> f32 {
    let past = stops.partition_point(|stop| stop.0[0] <= at);
    stops[past.max(1) - 1].at(at.max(stops[0].0[0]))
}

/// A smooth radius through each (part, radius), whose parts go up. Between two
/// of them it never goes beyond either, and it is even before the first and
/// after the last. Two parabolas from each to the next, which meet halfway.
pub fn smooth(points: &[(f32, f32)]) -> Vec<Stop> {
    let gaps: Vec<[f32; 2]> = points
        .windows(2)
        .map(|p| {
            let wide = p[1].0 - p[0].0;
            [wide, (p[1].1 - p[0].1) / wide]
        })
        .collect();
    // With slopes of the same sign at both ends, and neither more than twice
    // that of the line between, the parabolas do not turn back.
    let within = |slope: f32, line: f32| match slope * line > 0.0 {
        true => slope.signum() * slope.abs().min(2.0 * line.abs()),
        false => 0.0,
    };
    // An end on the way goes on evenly. One at the end of the wire does not.
    let end = |inside: bool, near: [f32; 2], next: Option<&[f32; 2]>| match next {
        _ if inside => 0.0,
        None => near[1],
        Some(next) => {
            let bend = (near[1] - next[1]) * near[0] / (near[0] + next[0]);
            within(near[1] + bend, near[1])
        }
    };
    let slope = |i: usize| match (i.checked_sub(1).map(|i| gaps[i]), gaps.get(i)) {
        (Some(a), Some(b)) if a[1] * b[1] > 0.0 => {
            let (x, y) = (2.0 * b[0] + a[0], b[0] + 2.0 * a[0]);
            within(within((x + y) / (x / a[1] + y / b[1]), a[1]), b[1])
        }
        (Some(_), Some(_)) | (None, None) => 0.0,
        (None, Some(b)) => end(points[0].0 > 1e-4, *b, gaps.get(1)),
        (Some(a), None) => end(points[i].0 < 0.9999, a, i.checked_sub(2).map(|i| &gaps[i])),
    };
    let mut out = vec![Stop::even(points[0].1)];
    for (i, [wide, line]) in gaps.iter().enumerate() {
        let ((from, radius), first, last) = (points[i], slope(i), slope(i + 1));
        let off = (first - line).abs().max((last - line).abs());
        if off <= 1e-4 * line.abs() {
            out.push(Stop([from, radius, *line, 0.0]));
            continue;
        }
        let middle = 2.0 * line - (first + last) / 2.0;
        let one = Stop([from, radius, first, (middle - first) / wide]);
        let half = from + wide / 2.0;
        let two = Stop([half, one.at(half), middle, (last - middle) / wide]);
        out.extend([one, two]);
    }
    let last = points[points.len() - 1];
    out.push(Stop([last.0, last.1, 0.0, 0.0]));
    out
}

/// The records of a wire. In turn, each point with the radius there, and the
/// direction of the arc that follows, as long as the arc, with how fast the
/// radius grows where it starts.
pub fn records(arcs: &[Arc], stops: &[Stop]) -> (Instruction, Vec<Instruction>) {
    let total: f32 = arcs.iter().map(|arc| arc.size).sum();
    let bits = |v: Point, last: f32| [v[0], v[1], v[2], last].map(f32::to_bits);
    let mut out = Vec::new();
    let mut walked = 0.0;
    let mut end = ([0.0; 3], 0.0);
    for arc in arcs {
        let (from, to) = (walked / total, (walked + arc.size) / total);
        let mut cuts = vec![from];
        for stop in stops {
            if stop.0[0] > cuts[cuts.len() - 1] + APART && stop.0[0] < to - APART {
                cuts.push(stop.0[0]);
            }
        }
        cuts.push(to);
        for part in cuts.windows(2) {
            let middle = (part[0] + part[1]) / 2.0;
            let after = stops.partition_point(|stop| stop.0[0] <= middle);
            let stop = stops[after.max(1) - 1];
            let long = part[1] - part[0];
            let mut count = 1.0f32;
            if stop.0[2] != 0.0 || stop.0[3] != 0.0 {
                let turn = arc.turning * total * long;
                let bend = 2.0 * stop.0[3].abs() * long / total;
                count = (turn / TURN).max(bend / BEND).ceil().clamp(1.0, 64.0);
            }
            for i in 0..count as usize {
                let [a, b] = [i, i + 1].map(|i| part[0] + long * i as f32 / count);
                let along = |x: f32| ((x - from) * total).clamp(0.0, arc.size);
                let (s, e) = (along(a), along(b));
                let piece = if s == 0.0 && e == arc.size {
                    *arc
                } else {
                    arc.part(s, e)
                };
                out.push(bits(piece.from, stop.at(a).max(0.0)));
                let way = piece.way.map(|x| x * piece.size);
                out.push(bits(way, stop.slope(a) / total));
                end = (piece.at(piece.size), stop.at(b).max(0.0));
            }
        }
        walked += arc.size;
    }
    out.push(bits(end.0, end.1));
    ([WIRE, out.len() as u32, 0, 0], out)
}
