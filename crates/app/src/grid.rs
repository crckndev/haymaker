//! Where groups of clips go in the library. Numbers only, no drawing.

use std::ops::Range;

/// The line with the map and result, and the space below it.
const HEADING: f32 = 48.;
/// The space and text below a picture.
const LABEL: f32 = crate::cards::TEXT;
const COLUMN_GAP: f32 = 16.;
const ROW_GAP: f32 = 14.;
const MATCH_GAP: f32 = 30.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The library laid out for one width.
pub struct Grid {
    width: f32,
    columns: usize,
    heading: f32,
    picture_height: f32,
    /// Top of every match, and the end of the last one.
    tops: Vec<f32>,
}

impl Grid {
    /// `clips` is the number of clips in each group. Cards are at least `narrowest` wide.
    pub fn new(
        width: f32,
        narrowest: f32,
        headings: bool,
        clips: impl Iterator<Item = usize>,
    ) -> Self {
        let columns = (((width + COLUMN_GAP) / (narrowest + COLUMN_GAP)) as usize).max(1);
        let heading = if headings { HEADING } else { 0. };
        let picture = (width + COLUMN_GAP) / columns as f32 - COLUMN_GAP;
        let picture_height = (picture * 9. / 16.).round();
        let mut tops = vec![0.];
        let mut y = 0.;
        for count in clips {
            let rows = count.div_ceil(columns) as f32;
            y += heading + rows * (picture_height + LABEL + ROW_GAP) - ROW_GAP + MATCH_GAP;
            tops.push(y);
        }
        Self {
            width,
            columns,
            heading,
            picture_height,
            tops,
        }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn height(&self) -> f32 {
        self.tops[self.tops.len() - 1]
    }

    pub fn heading(&self, index: usize) -> f32 {
        self.tops[index]
    }

    /// The picture of a clip.
    pub fn picture(&self, index: usize, clip: usize) -> Rect {
        let pitch = (self.width + COLUMN_GAP) / self.columns as f32;
        let (row, column) = ((clip / self.columns) as f32, (clip % self.columns) as f32);
        // Rounding both edges keeps the right side of the grid straight.
        let x = (column * pitch).round();
        let right = ((column + 1.) * pitch - COLUMN_GAP).round();
        let y = self.tops[index] + self.heading + row * (self.picture_height + LABEL + ROW_GAP);
        Rect {
            x,
            y,
            w: right - x,
            h: self.picture_height,
        }
    }

    /// The picture together with its label.
    pub fn card(&self, index: usize, clip: usize) -> Rect {
        let picture = self.picture(index, clip);
        Rect {
            h: picture.h + LABEL,
            ..picture
        }
    }

    /// The matches that touch the part from `top` to `bottom`.
    pub fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let count = self.tops.len() - 1;
        let first = self.tops[1..].partition_point(|&end| end <= top);
        let last = self.tops[..count].partition_point(|&start| start < bottom);
        first..last.max(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_up_with_both_sides() {
        for width in [688., 1068., 1069., 1707.] {
            let grid = Grid::new(width, 240., true, [9].into_iter());
            let last = grid.picture(0, grid.columns() - 1);
            assert_eq!(grid.picture(0, 0).x, 0.);
            assert_eq!(last.x + last.w, width);
            let gap = grid.picture(0, 1).x - grid.picture(0, 0).w;
            assert!((COLUMN_GAP - 1. ..=COLUMN_GAP + 1.).contains(&gap));
        }
    }

    #[test]
    fn finds_what_is_visible() {
        let grid = Grid::new(1068., 240., true, [4, 2, 30, 1].into_iter());
        assert_eq!(grid.visible(0., 10.), 0..1);
        assert_eq!(grid.visible(0., grid.height()), 0..4);
        let third = grid.heading(2);
        assert_eq!(grid.visible(third, third + 1.), 2..3);
        assert_eq!(grid.visible(third - 1., third + 1.), 1..3);
        assert_eq!(grid.visible(grid.height(), grid.height() + 100.), 4..4);
        assert_eq!(
            Grid::new(1068., 240., true, [].into_iter()).visible(0., 500.),
            0..0
        );
    }
}
