//! Visual template + YCbCr color-appearance tracker for Tap-to-Lock on any person or object.

use crate::types::{Detection, Rect};

const PATCH_W: usize = 12;
const PATCH_H: usize = 14;
const PATCH_LEN: usize = PATCH_W * PATCH_H;

/// Tracks a user-tapped person or object across frames using YCbCr appearance + gradient matching.
pub struct TargetTracker {
    locked: bool,
    last_box: Rect,
    tpl_y: [f32; PATCH_LEN],
    tpl_cb: [f32; PATCH_LEN],
    tpl_cr: [f32; PATCH_LEN],
    lost_frames: u32,
}

impl TargetTracker {
    pub fn new() -> Self {
        Self {
            locked: false,
            last_box: Rect::new(0.4, 0.4, 0.2, 0.22),
            tpl_y: [0.0; PATCH_LEN],
            tpl_cb: [0.0; PATCH_LEN],
            tpl_cr: [0.0; PATCH_LEN],
            lost_frames: 0,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn clear(&mut self) {
        self.locked = false;
        self.lost_frames = 0;
    }

    /// Locks onto the target centered at upright normalized `(norm_x, norm_y)`.
    pub fn lock_at(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        grid_w: usize,
        grid_h: usize,
        luma: &[f32],
        cb_grid: &[f32],
        cr_grid: &[f32],
    ) {
        let w = 0.20f32;
        let h = 0.24f32;
        let box_rect = Rect::new(norm_x - w * 0.5, norm_y - h * 0.5, w, h).clamp_unit();
        self.last_box = box_rect;
        self.extract_patch(box_rect, grid_w, grid_h, luma, cb_grid, cr_grid, 1.0);
        self.locked = true;
        self.lost_frames = 0;
    }

    /// Searches around `last_box` and returns the tracked `Detection` if found.
    pub fn track(
        &mut self,
        grid_w: usize,
        grid_h: usize,
        luma: &[f32],
        cb_grid: &[f32],
        cr_grid: &[f32],
        motion_grid: &[f32],
    ) -> Option<Detection> {
        if !self.locked {
            return None;
        }

        let box_gw = ((self.last_box.width * grid_w as f32).round() as isize).max(8);
        let box_gh = ((self.last_box.height * grid_h as f32).round() as isize).max(8);

        let cur_gx = (self.last_box.x * grid_w as f32).round() as isize;
        let cur_gy = (self.last_box.y * grid_h as f32).round() as isize;

        // Expand search radius if target was temporarily occluded.
        let radius = if self.lost_frames > 0 { 26 } else { 18 };
        let min_gx = (cur_gx - radius).max(0);
        let max_gx = (cur_gx + radius).min(grid_w as isize - box_gw);
        let min_gy = (cur_gy - radius).max(0);
        let max_gy = (cur_gy + radius).min(grid_h as isize - box_gh);

        let mut best_score = -1.0f32;
        let mut best_gx = cur_gx.clamp(0, (grid_w as isize - box_gw).max(0));
        let mut best_gy = cur_gy.clamp(0, (grid_h as isize - box_gh).max(0));
        let mut best_motion = 0.0f32;

        let mut gy = min_gy;
        while gy <= max_gy {
            let mut gx = min_gx;
            while gx <= max_gx {
                let (sim, mot) = self.score_window(
                    gx as usize,
                    gy as usize,
                    box_gw as usize,
                    box_gh as usize,
                    grid_w,
                    luma,
                    cb_grid,
                    cr_grid,
                    motion_grid,
                );
                // Slight spatial prior to avoid jumping to distant lookalike background.
                let dx = (gx - cur_gx) as f32 / radius.max(1) as f32;
                let dy = (gy - cur_gy) as f32 / radius.max(1) as f32;
                let dist_pen = (dx * dx + dy * dy) * 0.06;
                let score = sim - dist_pen;
                if score > best_score {
                    best_score = score;
                    best_gx = gx;
                    best_gy = gy;
                    best_motion = mot;
                }
                gx += 2;
            }
            gy += 2;
        }

        // Refine at 1-cell precision around best coarse match.
        let ref_min_x = (best_gx - 2).max(0);
        let ref_max_x = (best_gx + 2).min((grid_w as isize - box_gw).max(0));
        let ref_min_y = (best_gy - 2).max(0);
        let ref_max_y = (best_gy + 2).min((grid_h as isize - box_gh).max(0));

        for ry in ref_min_y..=ref_max_y {
            for rx in ref_min_x..=ref_max_x {
                let (sim, mot) = self.score_window(
                    rx as usize,
                    ry as usize,
                    box_gw as usize,
                    box_gh as usize,
                    grid_w,
                    luma,
                    cb_grid,
                    cr_grid,
                    motion_grid,
                );
                if sim > best_score {
                    best_score = sim;
                    best_gx = rx;
                    best_gy = ry;
                    best_motion = mot;
                }
            }
        }

        if best_score >= 0.42 {
            self.lost_frames = 0;
            let new_box = Rect::new(
                best_gx as f32 / grid_w as f32,
                best_gy as f32 / grid_h as f32,
                box_gw as f32 / grid_w as f32,
                box_gh as f32 / grid_h as f32,
            )
            .clamp_unit();
            self.last_box = new_box;

            // Gentle template adaptation when lock is strong.
            if best_score >= 0.68 {
                self.extract_patch(new_box, grid_w, grid_h, luma, cb_grid, cr_grid, 0.06);
            }

            Some(Detection {
                bbox: new_box,
                confidence: best_score.clamp(0.0, 1.0),
                motion_score: best_motion,
            })
        } else {
            self.lost_frames = self.lost_frames.saturating_add(1);
            if self.lost_frames <= 30 {
                // Hold last known box briefly while re-acquiring.
                Some(Detection {
                    bbox: self.last_box,
                    confidence: 0.45,
                    motion_score: 0.0,
                })
            } else {
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_patch(
        &mut self,
        rect: Rect,
        grid_w: usize,
        grid_h: usize,
        luma: &[f32],
        cb_grid: &[f32],
        cr_grid: &[f32],
        alpha: f32,
    ) {
        for py in 0..PATCH_H {
            let ny = rect.y + (py as f32 + 0.5) / PATCH_H as f32 * rect.height;
            let gy = ((ny * grid_h as f32) as usize).min(grid_h - 1);
            for px in 0..PATCH_W {
                let nx = rect.x + (px as f32 + 0.5) / PATCH_W as f32 * rect.width;
                let gx = ((nx * grid_w as f32) as usize).min(grid_w - 1);
                let g_idx = gy * grid_w + gx;
                let p_idx = py * PATCH_W + px;

                self.tpl_y[p_idx] = self.tpl_y[p_idx] * (1.0 - alpha) + luma[g_idx] * alpha;
                self.tpl_cb[p_idx] = self.tpl_cb[p_idx] * (1.0 - alpha) + cb_grid[g_idx] * alpha;
                self.tpl_cr[p_idx] = self.tpl_cr[p_idx] * (1.0 - alpha) + cr_grid[g_idx] * alpha;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn score_window(
        &self,
        gx0: usize,
        gy0: usize,
        win_w: usize,
        win_h: usize,
        grid_w: usize,
        luma: &[f32],
        cb_grid: &[f32],
        cr_grid: &[f32],
        motion_grid: &[f32],
    ) -> (f32, f32) {
        let mut diff_sum = 0.0f32;
        let mut mot_sum = 0.0f32;
        for py in 0..PATCH_H {
            let gy = gy0 + (py * win_h) / PATCH_H;
            let row = gy * grid_w;
            for px in 0..PATCH_W {
                let gx = gx0 + (px * win_w) / PATCH_W;
                let g_idx = row + gx;
                let p_idx = py * PATCH_W + px;

                let dy = (luma[g_idx] - self.tpl_y[p_idx]).abs() / 255.0;
                let dcb = (cb_grid[g_idx] - self.tpl_cb[p_idx]).abs() / 128.0;
                let dcr = (cr_grid[g_idx] - self.tpl_cr[p_idx]).abs() / 128.0;
                diff_sum += dy * 0.45 + dcb * 0.275 + dcr * 0.275;
                mot_sum += motion_grid[g_idx];
            }
        }
        let mean_diff = diff_sum / PATCH_LEN as f32;
        let similarity = (1.0 - mean_diff * 2.2).clamp(0.0, 1.0);
        (similarity, mot_sum / PATCH_LEN as f32)
    }
}

impl Default for TargetTracker {
    fn default() -> Self {
        Self::new()
    }
}
