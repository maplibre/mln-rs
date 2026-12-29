//! Signed distance fields for raster coverage and vector outlines.

#[cfg(feature = "outline")]
pub mod outline;

// Based on https://github.com/mapbox/tiny-sdf, which is in turn based on
// the Felzenszwalb/Huttenlocher distance transform paper
// (https://cs.brown.edu/~pff/papers/dt-final.pdf).

// The distances are `f32`, which is faster than `f64` and rounds a rare
// pixel one level away from it.
const INF: f32 = 1e20;

/// One parabola of the lower envelope: rooted at `root` with the height
/// `value` (and precomputed `height = value + root * root`), and lowest from
/// `start` until the next parabola's `start`.
#[derive(Clone, Copy)]
struct Parabola {
    root: f32,
    value: f32,
    height: f32,
    start: f32,
}

/// 1D squared distance transform of `line`, in place. `envelope` is scratch.
fn edt1d(line: &mut [f32], envelope: &mut Vec<Parabola>) {
    let Some((&first, rest)) = line.split_first() else {
        return;
    };
    // A uniform line, such as a column of a glyph's padding, transforms to
    // itself.
    if rest.iter().all(|&value| value == first) {
        return;
    }

    // The lower envelope of the parabolas. A parabola at INF is never the
    // lowest while one isn't, so the envelope leaves them out; a line of
    // nothing but INF is uniform.
    envelope.clear();
    for (q, &value) in line.iter().enumerate() {
        if value >= INF {
            continue;
        }
        let q = q as f32;
        let height = value + q * q;
        let start = loop {
            let Some(top) = envelope.last() else { break -INF };
            let start = (height - top.height) / (2.0 * (q - top.root));
            if start > top.start {
                break start;
            }
            envelope.pop();
        };
        envelope.push(Parabola { root: q, value, height, start });
    }

    let mut parabolas = envelope.iter();
    let Some(mut current) = parabolas.next() else {
        return;
    };
    let mut next = parabolas.next();
    for (q, out) in line.iter_mut().enumerate() {
        let q = q as f32;
        while let Some(parabola) = next.filter(|parabola| parabola.start < q) {
            current = parabola;
            next = parabolas.next();
        }
        let distance = q - current.root;
        *out = distance * distance + current.value;
    }
}

/// 2D Euclidean distance transform of `data`, `width` pixels wide, in place:
/// squared along the columns, then the rows' square roots.
fn edt(data: &mut [f32], width: usize, column: &mut Vec<f32>, envelope: &mut Vec<Parabola>) {
    for x in 0..width {
        column.clear();
        column.extend(data[x..].iter().step_by(width));
        edt1d(column, envelope);
        for (pixel, &value) in data[x..].iter_mut().step_by(width).zip(column.iter()) {
            *pixel = value;
        }
    }
    for row in data.chunks_exact_mut(width) {
        edt1d(row, envelope);
        for pixel in row {
            *pixel = pixel.sqrt();
        }
    }
}

/// Reusable scratch buffers for [`transform`].
#[derive(Default)]
pub struct SdfScratch {
    grid_outer: Vec<f32>,
    grid_inner: Vec<f32>,
    column: Vec<f32>,
    envelope: Vec<Parabola>,
}

impl SdfScratch {
    #[must_use]
    pub const fn new() -> Self {
        Self { grid_outer: Vec::new(), grid_inner: Vec::new(), column: Vec::new(), envelope: Vec::new() }
    }
}

/// Converts a rectangular coverage mask to a distance field. The input
/// must consist of whole rows of `width` bytes. Invalid masks yield no pixels.
#[must_use]
pub fn transform(input: &[u8], width: usize, radius: f64, cutoff: f64, scratch: &mut SdfScratch) -> Vec<u8> {
    if width == 0 || input.is_empty() || !input.len().is_multiple_of(width) {
        return Vec::new();
    }
    let size = input.len();
    // `grid_outer` measures the distance to the glyph, and `grid_inner` the
    // distance to its outside: each starts at 0 where a pixel is what it
    // measures the distance to, at INF where it isn't, and in between where
    // the pixel is partly covered.
    scratch.grid_outer.clear();
    scratch.grid_inner.clear();
    scratch.grid_outer.reserve(size);
    scratch.grid_inner.reserve(size);
    for &alpha in input {
        let (outer, inner) = match alpha {
            255 => (0.0, INF),
            0 => (INF, 0.0),
            _ => {
                let a = f64::from(alpha) / 255.0;
                ((0.5 - a).max(0.0).powi(2) as f32, (a - 0.5).max(0.0).powi(2) as f32)
            }
        };
        scratch.grid_outer.push(outer);
        scratch.grid_inner.push(inner);
    }

    let max_dimension = width.max(size / width);
    scratch.column.reserve(max_dimension.saturating_sub(scratch.column.capacity()));
    scratch.envelope.reserve(max_dimension.saturating_sub(scratch.envelope.capacity()));
    edt(&mut scratch.grid_outer, width, &mut scratch.column, &mut scratch.envelope);
    edt(&mut scratch.grid_inner, width, &mut scratch.column, &mut scratch.envelope);

    let mut data = Vec::with_capacity(size);
    for (&outer, &inner) in scratch.grid_outer.iter().zip(&scratch.grid_inner) {
        let distance = f64::from(outer - inner);
        data.push(round_to_alpha(255.0 - 255.0 * (distance / radius + cutoff)));
    }
    data
}

/// Rounds to the nearest integer, halfway cases away from zero, clamped to
/// 0-255.
fn round_to_alpha(x: f64) -> u8 {
    if x.is_nan() || x <= 0.0 {
        0
    } else if x >= 255.0 {
        255
    } else {
        let whole = x as u8;
        // The subtraction is exact.
        if x - f64::from(whole) >= 0.5 { whole + 1 } else { whole }
    }
}
