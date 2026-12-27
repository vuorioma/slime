//! Measures the scenes in `benchmark` as PILLARS.md says and compares them
//! with a saved baseline: PSNR, lines of code, and milliseconds. The
//! PSNR says how close a scene's picture is to its reference, which is
//! typically a photo.
use crate::{gpu, slime, texture};
use std::{
    collections::BTreeMap,
    fmt::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How many times a scene goes from code to screen, after a first time that
/// does not count.
const RUNS: usize = 5;

/// The longer side of a picture, in pixels. Large enough to see a difference
/// of 1% in the time.
const SIDE: u32 = 384;

/// The build this is. Encoding is much slower without optimisation, so
/// times of different builds cannot be compared.
const BUILD: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

/// The time in the middle, in milliseconds.
fn middle(mut times: Vec<Duration>) -> f64 {
    times.sort();
    times[times.len() / 2].as_secs_f64() * 1000.0
}

/// How close two pictures of the same size are, in decibels: the peak
/// signal-to-noise ratio. Higher is closer, and infinite is identical.
fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let squares = a
        .iter()
        .zip(b)
        .map(|(a, b)| (a.abs_diff(*b) as f64).powi(2));
    let error = squares.sum::<f64>() / a.len() as f64;
    10.0 * (255.0 * 255.0 / error).log10()
}

/// A PSNR for the table.
fn decibels(psnr: f64) -> String {
    if psnr.is_infinite() {
        "identical".into()
    } else {
        format!("{psnr:.2} dB")
    }
}

/// The change from the baseline's PSNR to this one, for the table.
fn closer(numbers: &Numbers, name: &str, now: f64) -> String {
    let Some(before) = numbers.get(name).and_then(|n| n.parse::<f64>().ok()) else {
        return "new".into();
    };
    // The baseline has two decimals.
    if before == now || (before - now).abs() < 0.005 {
        "same".into()
    } else if before.is_infinite() || now.is_infinite() {
        format!("was {}", decibels(before))
    } else {
        format!("{:+.2} dB", now - before)
    }
}

/// The camera of a scene: its position and what it looks at, as in
/// `0,30,-140 0,20,0`, and how much larger to draw the picture than the part
/// of it that counts. That is 1 unless a field of view follows, which is
/// for a photo that shows less than Slime's own camera. Lines that start
/// with # are comments.
fn camera(text: &str) -> std::result::Result<(gpu::Camera, f64), String> {
    let lines = text.lines().filter(|line| !line.trim().starts_with('#'));
    let parts: Vec<_> = lines.flat_map(str::split_whitespace).collect();
    let (position, target, view) = match parts[..] {
        [position, target] => (position, target, None),
        [position, target, view] => (position, target, Some(view)),
        _ => return Err("it needs a position and a target, as x,y,z x,y,z".into()),
    };
    let larger = view.map_or(Ok(1.0), |view| {
        let degrees: f64 = view
            .parse()
            .map_err(|_| format!("the field of view is a number of degrees, not {view}"))?;
        // Slime's own is one half to each side at FOCAL.
        let larger = 1.0 / (degrees.to_radians() / 2.0).tan() / gpu::FOCAL;
        // Up to 1.0001 for one that is Slime's own but rounded.
        if (0.9999..=8.0).contains(&larger) {
            Ok(larger.max(1.0))
        } else {
            let most = (1.0 / gpu::FOCAL).atan().to_degrees() * 2.0;
            Err(format!(
                "the field of view goes from 6 to {most:.1} degrees"
            ))
        }
    })?;
    let position = crate::point_from("the camera's position", position)?;
    let target = crate::point_from("the camera's target", target)?;
    let camera = crate::aim(Some(position), Some(target))?.ok_or("no camera")?;
    Ok((camera, larger))
}

/// A side of the picture to draw, for one of which `side` pixels in the
/// middle count. The same number is left over at both ends.
fn drawn(side: u32, larger: f64) -> u32 {
    side + 2 * ((side as f64 * (larger - 1.0) / 2.0).round() as u32)
}

/// The middle of a picture with N values a pixel.
fn middle_of<const N: usize, T: Copy>(all: &[T], from: [u32; 2], to: [u32; 2]) -> Vec<T> {
    let [left, top] = [0, 1].map(|i| ((from[i] - to[i]) / 2) as usize);
    let rows = all.chunks_exact(from[0] as usize * N);
    rows.skip(top)
        .take(to[1] as usize)
        .flat_map(|row| &row[left * N..][..to[0] as usize * N])
        .copied()
        .collect()
}

/// A NumPy file of a picture with four numbers a pixel.
fn npy([width, height]: [u32; 2], numbers: &[f32]) -> Vec<u8> {
    let about =
        format!("{{'descr': '<f4', 'fortran_order': False, 'shape': ({height}, {width}, 4)}}");
    // Ten bytes come before the header, and the numbers start at a multiple
    // of 64. It ends in a line break.
    let length = (about.len() + 11).next_multiple_of(64) - 10;
    let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
    bytes.extend((length as u16).to_le_bytes());
    bytes.extend(format!("{about:<0$}\n", length - 1).bytes());
    bytes.extend(numbers.iter().flat_map(|n| n.to_le_bytes()));
    bytes
}

/// The size of the picture to compare with a reference of this size: the
/// same shape, with the longer side at SIDE.
fn fitted(width: u32, height: u32) -> [u32; 2] {
    let longer = width.max(height).max(1);
    [width, height].map(|side| ((side * SIDE + longer / 2) / longer).max(1))
}

/// The lines of a file.
fn lines(path: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text.lines().count())
}

/// What is in a folder, by name.
fn listed(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

/// The numbers of a run or a baseline by name, as in `sanctum draw`. The
/// file has one on each line, with the value after an equals sign.
type Numbers = BTreeMap<String, String>;

fn parse(text: &str) -> Numbers {
    let pairs = text.lines().filter_map(|line| line.split_once('='));
    pairs
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect()
}

/// The change from the baseline's number to this one, for the table.
fn change(numbers: &Numbers, name: &str, now: f64, percent: bool) -> String {
    let Some(before) = numbers.get(name).and_then(|n| n.parse::<f64>().ok()) else {
        return "new".into();
    };
    if percent {
        format!("{:+.1}%", (now / before - 1.0) * 100.0)
    } else if now == before {
        "same".into()
    } else {
        format!("{:+}", now - before)
    }
}

/// The reference of a scene, brought to the size of the picture to compare
/// with it. None if the scene has none.
fn reference(path: &Path) -> Result<Option<([u32; 2], Vec<u8>)>> {
    if !path.exists() {
        return Ok(None);
    }
    let image = texture::read(path)?;
    let size = fitted(image.width, image.height);
    let rgba = gpu::resized(&image, size);
    let pixels = rgba.as_chunks::<4>().0.iter();
    let rgb = pixels.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect();
    Ok(Some((size, rgb)))
}

/// Measures every scene and prints the result. The pictures go to
/// target/benchmark. With `save` the numbers become the baseline.
pub fn run(root: &Path, save: bool) -> Result<()> {
    let folder = root.join("benchmark");
    let pictures = root.join("target").join("benchmark");
    std::fs::create_dir_all(&pictures)?;
    let numbers_file = folder.join("baseline.txt");
    let before = match std::fs::read_to_string(&numbers_file) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Numbers::new(),
        Err(e) => return Err(format!("{}: {e}", numbers_file.display()).into()),
    };
    let mut bench = pollster::block_on(gpu::benchmark::Bench::new())?;
    let mut now = Numbers::new();
    now.insert("adapter".into(), bench.adapter.clone());
    now.insert("build".into(), BUILD.into());
    println!("{}, {BUILD} build", bench.adapter);
    if before.is_empty() {
        println!("There is no baseline yet. --save-baseline makes one.");
    }
    // Times of another card or build say nothing about this one.
    let comparable = ["adapter", "build"]
        .iter()
        .all(|name| before.get(*name) == now.get(*name));
    if !before.is_empty() && !comparable {
        let of = |name| before.get(name).map_or("?", String::as_str);
        println!(
            "The baseline is from {}, {} build, so times are not compared.",
            of("adapter"),
            of("build")
        );
    }

    let scenes: Vec<_> = listed(&folder)?
        .into_iter()
        .filter_map(|folder| {
            let name = folder.file_name()?.to_string_lossy().into_owned();
            let file = folder.join(format!("{name}.slime"));
            file.exists().then_some((name, folder, file))
        })
        .collect();
    if scenes.is_empty() {
        return Err(format!("{}: no scenes", folder.display()).into());
    }

    let mut table = String::new();
    writeln!(table, "\n{:<28}{:>12}  change", "", "now")?;
    for (scene, folder, file) in &scenes {
        eprintln!("measuring {scene}");
        let list = folder.join("camera.txt");
        let (camera, larger) = std::fs::read_to_string(&list)
            .map_err(|e| e.to_string())
            .and_then(|text| camera(&text))
            .map_err(|e| format!("{}: {e}", list.display()))?;

        let right = reference(&folder.join("reference.png"))?;
        let size = right.as_ref().map_or([SIDE; 2], |(size, _)| *size);
        let whole_size = size.map(|side| drawn(side, larger));
        let picture = bench.picture(whole_size);

        let mut times: [Vec<Duration>; 2] = Default::default();
        // As in the viewer, the last program stays until the next is shown.
        let mut _last = None;
        for run in 0..=RUNS {
            let began = Instant::now();
            slime::forget();
            let source = std::fs::read_to_string(file)?;
            let program = slime::encode_with(&source, &crate::entry(file), &[], folder)
                .map_err(|e| format!("{}: {e}", file.display()))?;
            let draw = bench.show(&program, &camera, &picture);
            let whole = began.elapsed();
            // The first one warms up the interpreter.
            if run > 0 {
                for (times, time) in times.iter_mut().zip([whole, draw]) {
                    times.push(time);
                }
            }
            _last = Some(program);
        }
        let rgb = middle_of::<3, _>(&bench.pixels(&picture)?, whole_size, size);
        let out = pictures.join(format!("{scene}.png"));
        crate::png::write(&out, size[0], size[1], &rgb)?;
        // Its shape, for benchmark.py. After the times, which it would change.
        if let Some(program) = &_last {
            let shape = bench.shape(program, &camera, whole_size)?;
            let shape = npy(size, &middle_of::<4, _>(&shape, whole_size, size));
            std::fs::write(pictures.join(format!("{scene}_shape.npy")), shape)?;
        }
        let name = format!("{scene} PSNR");
        if let Some((_, right)) = right {
            let psnr = psnr(&right, &rgb);
            let change = closer(&before, &name, psnr);
            writeln!(table, "{name:<28}{:>12}  {change}", decibels(psnr))?;
            now.insert(name, format!("{psnr:.2}"));
        } else {
            writeln!(table, "{name:<28}{:>12}  no reference.png", "-")?;
        }
        for (what, times) in ["code to screen", "draw"].into_iter().zip(times) {
            let time = middle(times);
            let name = format!("{scene} {what}");
            let change = if comparable {
                change(&before, &name, time, true)
            } else {
                "-".into()
            };
            writeln!(table, "{name:<28}{:>12}  {change}", format!("{time:.1} ms"))?;
            now.insert(name, format!("{time:.2}"));
        }
        let name = format!("{scene} lines");
        let count = lines(file)?;
        writeln!(
            table,
            "{name:<28}{count:>12}  {}",
            change(&before, &name, count as f64, false)
        )?;
        now.insert(name, count.to_string());
    }

    let mut examples = 0;
    for path in listed(&root.join("examples"))? {
        if path.extension().is_some_and(|kind| kind == "slime") {
            examples += lines(&path)?;
        }
    }
    let page = lines(&root.join("web").join("slime.html"))?;
    for (name, count) in [("language page lines", page), ("example lines", examples)] {
        writeln!(
            table,
            "{name:<28}{count:>12}  {}",
            change(&before, name, count as f64, false)
        )?;
        now.insert(name.into(), count.to_string());
    }
    print!("{table}");
    println!("The pictures are in {}", pictures.display());

    if save {
        let text: String = now
            .iter()
            .map(|(name, value)| format!("{name} = {value}\n"))
            .collect();
        std::fs::write(&numbers_file, text)?;
        println!("Saved as the baseline in {}", numbers_file.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closer_pictures_have_a_higher_psnr() {
        let old = [100; 6];
        assert_eq!(psnr(&old, &old), f64::INFINITY);
        // Off by 10 everywhere: 20 log10(255 / 10).
        assert!((psnr(&old, &[110; 6]) - 28.1308).abs() < 1e-4);
        assert!(psnr(&old, &[101; 6]) > psnr(&old, &[110; 6]));
        assert_eq!(psnr(&[0; 3], &[255; 3]), 0.0);
    }

    #[test]
    fn a_psnr_is_told_against_the_baseline() {
        let before = parse("a PSNR = inf\nb PSNR = 20.00\n");
        assert_eq!(closer(&before, "a PSNR", f64::INFINITY), "same");
        assert_eq!(closer(&before, "a PSNR", 40.0), "was identical");
        assert_eq!(closer(&before, "b PSNR", 21.5), "+1.50 dB");
        assert_eq!(closer(&before, "b PSNR", 20.004), "same");
        assert_eq!(closer(&before, "c PSNR", 20.0), "new");
    }

    #[test]
    fn a_camera_is_a_position_and_a_target() {
        let (read, larger) = camera("# a comment\n0,1,-9 0,1,0\n").unwrap();
        assert_eq!((read.distance, read.target), (9.0, [0.0, 1.0, 0.0]));
        assert_eq!(larger, 1.0);
        assert!(camera("0,1,-9").is_err() && camera("").is_err());
    }

    #[test]
    fn a_narrower_view_is_the_middle_of_a_larger_picture() {
        let (_, larger) = camera("0,1,-9 0,1,0 22.86").unwrap();
        assert!((larger - 2.0191).abs() < 1e-3, "{larger}");
        assert!(camera("0,1,-9 0,1,0 60").is_err() && camera("0,1,-9 0,1,0 wide").is_err());
        assert_eq!([drawn(100, 1.0), drawn(100, 1.31)], [100, 132]);
        let numbered: Vec<u8> = (0..4 * 4).flat_map(|i| [i; 3]).collect();
        let middle = middle_of::<3, _>(&numbered, [4, 4], [2, 2]);
        assert_eq!(middle, [5, 6, 9, 10].map(|i| [i; 3]).concat());
    }

    #[test]
    fn a_shape_is_written_for_numpy() {
        let numbers: Vec<f32> = (0..2 * 3 * 4).map(|i| i as f32).collect();
        let bytes = npy([3, 2], &numbers);
        let start = bytes.len() - numbers.len() * 4;
        assert_eq!(start % 64, 0);
        let length = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
        assert_eq!((length + 10, bytes[start - 1]), (start, b'\n'));
        let header = std::str::from_utf8(&bytes[10..start]).unwrap();
        assert!(header.contains("'shape': (2, 3, 4)"), "{header}");
        assert_eq!(bytes[start + 4..][..4], 1f32.to_le_bytes());
    }

    #[test]
    fn a_picture_has_the_shape_of_its_reference() {
        assert_eq!(fitted(4000, 3000), [384, 288]);
        assert_eq!(fitted(100, 200), [192, 384]);
        assert_eq!(fitted(384, 384), [384, 384]);
    }

    #[test]
    fn the_middle_time_ignores_an_outlier() {
        let ms = Duration::from_millis;
        assert_eq!(middle(vec![ms(900), ms(10), ms(12)]), 12.0);
    }

    #[test]
    fn changes_are_told_against_the_baseline() {
        let before = parse("a draw = 200.00\na lines = 30\n");
        assert_eq!(change(&before, "a draw", 210.0, true), "+5.0%");
        assert_eq!(change(&before, "a lines", 28.0, false), "-2");
        assert_eq!(change(&before, "a lines", 30.0, false), "same");
        assert_eq!(change(&before, "b lines", 30.0, false), "new");
    }
}
