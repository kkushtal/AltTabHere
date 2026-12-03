//! Pure geometry: places the tiles in centered, wrapping rows.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Tile {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Debug)]
pub struct Layout {
    pub tiles: Vec<Tile>,
    pub width: i32,
    pub height: i32,
}

/// Sizes in pixels, already scaled for the monitor's DPI.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub preview_height: i32,
    pub header: i32,
    pub padding: i32,
    pub gap: i32,
}

const MIN_ASPECT: f32 = 0.6;
const MAX_ASPECT: f32 = 2.2;
const MIN_PREVIEW_HEIGHT: i32 = 24;

/// Shrinks the previews until every tile fits in `max_w` x `max_h`.
pub fn compute(aspects: &[f32], m: Metrics, max_w: i32, max_h: i32) -> Layout {
    let mut preview = m.preview_height;
    loop {
        let layout = place(aspects, m, preview, max_w);
        if layout.height <= max_h || preview <= MIN_PREVIEW_HEIGHT {
            return layout;
        }
        preview = (preview * 9 / 10).max(MIN_PREVIEW_HEIGHT);
    }
}

fn place(aspects: &[f32], m: Metrics, preview: i32, max_w: i32) -> Layout {
    let inner = max_w - 2 * m.gap;
    let tile_h = m.header + preview + 2 * m.padding;
    let mut rows: Vec<Vec<i32>> = vec![Vec::new()];
    let mut row_w = 0;
    for aspect in aspects {
        let w = (preview as f32 * aspect.clamp(MIN_ASPECT, MAX_ASPECT)) as i32 + 2 * m.padding;
        let w = w.min(inner);
        let needed = if row_w == 0 { w } else { row_w + m.gap + w };
        if row_w > 0 && needed > inner {
            rows.push(vec![w]);
            row_w = w;
        } else {
            rows.last_mut().unwrap().push(w);
            row_w = needed;
        }
    }

    let width_of = |row: &Vec<i32>| row.iter().sum::<i32>() + m.gap * (row.len() as i32 - 1).max(0);
    let widest = rows.iter().map(width_of).max().unwrap_or(0);
    let mut tiles = Vec::with_capacity(aspects.len());
    let mut y = m.gap;
    for row in &rows {
        let mut x = m.gap + (widest - width_of(row)) / 2;
        for &w in row {
            tiles.push(Tile { x, y, w, h: tile_h });
            x += w + m.gap;
        }
        y += tile_h + m.gap;
    }
    Layout { tiles, width: widest + 2 * m.gap, height: y }
}

/// Index of the tile in the row above (`down == false`) or below that is horizontally
/// closest to `from`. Stays put at the edges.
pub fn vertical_neighbor(tiles: &[Tile], from: usize, down: bool) -> usize {
    let t = tiles[from];
    let row_y = if down {
        tiles.iter().map(|o| o.y).filter(|&y| y > t.y).min()
    } else {
        tiles.iter().map(|o| o.y).filter(|&y| y < t.y).max()
    };
    let Some(row_y) = row_y else { return from };
    let center = |o: &Tile| o.x + o.w / 2;
    (0..tiles.len())
        .filter(|&i| tiles[i].y == row_y)
        .min_by_key(|&i| (center(&tiles[i]) - center(&t)).abs())
        .unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Metrics = Metrics { preview_height: 160, header: 32, padding: 8, gap: 16 };

    #[test]
    fn many_windows_fit_and_do_not_overlap() {
        let l = compute(&vec![1.78; 40], M, 1700, 900);
        assert!(l.width <= 1700 && l.height <= 900, "{}x{}", l.width, l.height);
        for (i, a) in l.tiles.iter().enumerate() {
            for b in &l.tiles[i + 1..] {
                let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn extreme_aspects_are_clamped() {
        let l = compute(&[100.0, 0.01], M, 1700, 900);
        assert!(l.tiles.iter().all(|t| t.w >= 90 && t.w <= 400));
    }

    #[test]
    fn vertical_moves_stop_at_edges() {
        let l = compute(&vec![1.78; 9], M, 1000, 900);
        assert_eq!(vertical_neighbor(&l.tiles, 0, false), 0);
        let below = vertical_neighbor(&l.tiles, 0, true);
        assert!(l.tiles[below].y > l.tiles[0].y);
        assert_eq!(vertical_neighbor(&l.tiles, 8, true), 8);
    }
}
