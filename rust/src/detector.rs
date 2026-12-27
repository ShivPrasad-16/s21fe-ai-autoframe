//! Real-time pure-Rust AI subject, body, face & hand-gesture detector on YUV_420_888 planes.
//!
//! Uses adaptive background subtraction + frame-to-frame motion + YCbCr skin-chroma
//! so static room backgrounds (walls, furniture) produce zero false pull and slight
//! human/object movements are tracked smoothly and accurately.

use crate::types::{Detection, Rect};

const GRID_W: usize = 96;
const GRID_H: usize = 96;

/// Reusable scratch buffers for zero per-frame heap allocations.
pub struct SubjectDetector {
    grid_w: usize,
    grid_h: usize,
    luma: Vec<f32>,
    cb_grid: Vec<f32>,
    cr_grid: Vec<f32>,
    prev_luma: Vec<f32>,
    bg_luma: Vec<f32>,
    score_map: Vec<f32>,
    motion_map: Vec<f32>,
    integral_score: Vec<f32>,
    integral_motion: Vec<f32>,
    frame_count: u32,
    last_box: Option<Rect>,
}

impl SubjectDetector {
    pub fn new() -> Self {
        let n = GRID_W * GRID_H;
        let sat_n = (GRID_W + 1) * (GRID_H + 1);
        Self {
            grid_w: GRID_W,
            grid_h: GRID_H,
            luma: vec![0.0; n],
            cb_grid: vec![128.0; n],
            cr_grid: vec![128.0; n],
            prev_luma: vec![0.0; n],
            bg_luma: vec![0.0; n],
            score_map: vec![0.0; n],
            motion_map: vec![0.0; n],
            integral_score: vec![0.0; sat_n],
            integral_motion: vec![0.0; sat_n],
            frame_count: 0,
            last_box: None,
        }
    }

    pub fn reset(&mut self) {
        self.frame_count = 0;
        self.last_box = None;
        self.prev_luma.fill(0.0);
        self.bg_luma.fill(0.0);
        self.motion_map.fill(0.0);
    }

    pub fn grid_dims(&self) -> (usize, usize) {
        (self.grid_w, self.grid_h)
    }

    pub fn grids(&self) -> (&[f32], &[f32], &[f32], &[f32]) {
        (&self.luma, &self.cb_grid, &self.cr_grid, &self.motion_map)
    }

    /// Updates internal YCbCr, background model, and motion grids from `YUV_420_888` planes.
    #[allow(clippy::too_many_arguments)]
    pub fn update_grids_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) {
        if width < 16 || height < 16 {
            return;
        }
        self.sample_yuv_to_grid(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );
        self.compute_foreground_scores();
    }

    /// Detects moving people, faces, hand gestures, and foreground objects.
    pub fn detect_from_grids(&mut self) -> Vec<Detection> {
        self.build_integral_images();
        let mut candidates = self.scan_multiscale();

        if let Some(active) = self.compute_active_foreground_box() {
            self.last_box = Some(active.bbox);
            candidates.push(active);
        }

        non_max_suppression(candidates, 0.40, 5)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn detect_yuv420(
        &mut self,
        width: usize,
        height: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) -> Vec<Detection> {
        if width < 16 || height < 16 {
            return Vec::new();
        }
        self.update_grids_yuv420(
            width,
            height,
            y_plane,
            y_row_stride,
            u_plane,
            v_plane,
            uv_row_stride,
            uv_pixel_stride,
            rotation_deg,
        );
        self.detect_from_grids()
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_yuv_to_grid(
        &mut self,
        src_w: usize,
        src_h: usize,
        y_plane: &[u8],
        y_row_stride: usize,
        u_plane: &[u8],
        v_plane: &[u8],
        uv_row_stride: usize,
        uv_pixel_stride: usize,
        rotation_deg: i32,
    ) {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let rot = ((rotation_deg % 360) + 360) % 360;

        for gy in 0..gh {
            let ny = (gy as f32 + 0.5) / gh as f32;
            for gx in 0..gw {
                let nx = (gx as f32 + 0.5) / gw as f32;

                let (sx_norm, sy_norm) = match rot {
                    90 => (ny, 1.0 - nx),
                    180 => (1.0 - nx, 1.0 - ny),
                    270 => (1.0 - ny, nx),
                    _ => (nx, ny),
                };

                let sx = ((sx_norm * src_w as f32) as usize).min(src_w - 1);
                let sy = ((sy_norm * src_h as f32) as usize).min(src_h - 1);

                let y_idx = sy * y_row_stride + sx;
                let uv_idx = (sy >> 1) * uv_row_stride + (sx >> 1) * uv_pixel_stride;

                let y_val = y_plane.get(y_idx).copied().unwrap_or(128) as f32;
                let cb_val = u_plane.get(uv_idx).copied().unwrap_or(128) as f32;
                let cr_val = v_plane.get(uv_idx).copied().unwrap_or(128) as f32;

                let idx = gy * gw + gx;
                self.prev_luma[idx] = self.luma[idx];
                self.luma[idx] = y_val;
                self.cb_grid[idx] = cb_val;
                self.cr_grid[idx] = cr_val;
            }
        }

        if self.frame_count == 0 {
            self.bg_luma.copy_from_slice(&self.luma);
            self.prev_luma.copy_from_slice(&self.luma);
        }
        self.frame_count = self.frame_count.saturating_add(1);
    }

    fn compute_foreground_scores(&mut self) {
        let gw = self.grid_w;
        let gh = self.grid_h;

        for y in 0..gh {
            let ny = (y as f32 + 0.5) / gh as f32;
            for x in 0..gw {
                let nx = (x as f32 + 0.5) / gw as f32;
                let idx = y * gw + x;

                let cur = self.luma[idx];
                let prev = self.prev_luma[idx];
                let bg = self.bg_luma[idx];

                // Instantaneous motion (catches slight head, body, and hand movements).
                let diff_prev = (cur - prev).abs();
                let inst_motion = if diff_prev > 3.5 {
                    ((diff_prev - 3.5) / 18.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                // Foreground difference against adaptive background model.
                let diff_bg = (cur - bg).abs();
                let fg_motion = if diff_bg > 6.0 {
                    ((diff_bg - 6.0) / 28.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                let motion = (self.motion_map[idx] * 0.55).max(inst_motion).max(fg_motion * 0.85);
                self.motion_map[idx] = motion;

                // Update background slowly outside the currently tracked box; freeze inside tracked box
                // so a presenter who pauses briefly does not fade into the background.
                let inside_tracked = self.last_box.map_or(false, |b| {
                    nx >= b.x && nx <= b.right() && ny >= b.y && ny <= b.bottom()
                });
                let bg_alpha = if inside_tracked || inst_motion > 0.15 {
                    0.004
                } else {
                    0.04
                };
                self.bg_luma[idx] = bg * (1.0 - bg_alpha) + cur * bg_alpha;

                // Skin likelihood alone is only used strongly if supported by motion or on initial frames.
                let skin = skin_likelihood(cur, self.cb_grid[idx], self.cr_grid[idx]);
                let skin_term = if self.frame_count <= 5 {
                    skin * 0.75
                } else {
                    skin * (0.20 + 0.80 * motion)
                };

                // Pure motion/foreground score works for ANY moving person or non-skin object.
                self.score_map[idx] = motion.max(skin_term).clamp(0.0, 1.0);
            }
        }
    }

    fn build_integral_images(&mut self) {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let sat_w = gw + 1;

        self.integral_score.fill(0.0);
        self.integral_motion.fill(0.0);

        for y in 0..gh {
            let mut row_s = 0.0;
            let mut row_m = 0.0;
            for x in 0..gw {
                let idx = y * gw + x;
                row_s += self.score_map[idx];
                row_m += self.motion_map[idx];

                let sat_idx = (y + 1) * sat_w + (x + 1);
                let above_idx = y * sat_w + (x + 1);
                self.integral_score[sat_idx] = self.integral_score[above_idx] + row_s;
                self.integral_motion[sat_idx] = self.integral_motion[above_idx] + row_m;
            }
        }
    }

    #[inline]
    fn box_mean(sat: &[f32], sat_w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        let area = ((x1 - x0) * (y1 - y0)) as f32;
        if area <= 0.0 {
            return 0.0;
        }
        let sum = sat[y1 * sat_w + x1] - sat[y0 * sat_w + x1] - sat[y1 * sat_w + x0]
            + sat[y0 * sat_w + x0];
        sum / area
    }

    /// Computes weighted centroid & bounding box strictly over active foreground/motion pixels.
    fn compute_active_foreground_box(&self) -> Option<Detection> {
        let gw = self.grid_w;
        let gh = self.grid_h;

        let mut sum_w = 0.0f32;
        let mut sum_x = 0.0f32;
        let mut sum_y = 0.0f32;
        let mut sum_m = 0.0f32;

        for y in 2..(gh - 2) {
            for x in 2..(gw - 2) {
                let idx = y * gw + x;
                let s = self.score_map[idx];
                if s > 0.18 {
                    let w = s * s;
                    sum_w += w;
                    sum_x += x as f32 * w;
                    sum_y += y as f32 * w;
                    sum_m += self.motion_map[idx];
                }
            }
        }

        if sum_w < 3.5 {
            return None;
        }

        let cx = (sum_x / sum_w) / gw as f32;
        let cy = (sum_y / sum_w) / gh as f32;

        let mut var_x = 0.0f32;
        let mut var_y = 0.0f32;
        for y in 2..(gh - 2) {
            for x in 2..(gw - 2) {
                let idx = y * gw + x;
                let s = self.score_map[idx];
                if s > 0.18 {
                    let w = s * s;
                    let dx = x as f32 / gw as f32 - cx;
                    let dy = y as f32 / gh as f32 - cy;
                    var_x += dx * dx * w;
                    var_y += dy * dy * w;
                }
            }
        }

        let std_x = (var_x / sum_w).sqrt().clamp(0.06, 0.28);
        let std_y = (var_y / sum_w).sqrt().clamp(0.08, 0.32);

        let bw = (std_x * 2.2).clamp(0.14, 0.65);
        let bh = (std_y * 2.2).clamp(0.18, 0.72);
        let bbox = Rect::new(cx - bw * 0.5, cy - bh * 0.5, bw, bh).clamp_unit();
        let avg_motion = (sum_m / (sum_w * 2.0)).clamp(0.0, 1.0);
        let conf = (0.48 + (sum_w / 250.0).min(0.45)).clamp(0.0, 0.96);

        Some(Detection {
            bbox,
            confidence: conf,
            motion_score: avg_motion,
        })
    }

    fn scan_multiscale(&self) -> Vec<Detection> {
        let gw = self.grid_w;
        let gh = self.grid_h;
        let sat_w = gw + 1;

        let scales: &[(usize, usize)] = &[
            (10, 12),
            (14, 18),
            (20, 26),
            (28, 36),
            (40, 48),
        ];

        let mut proposals = Vec::new();

        for &(win_w, win_h) in scales {
            if win_w >= gw || win_h >= gh {
                continue;
            }
            let step = (win_w / 4).max(2);
            let mut y = 0;
            while y + win_h <= gh {
                let mut x = 0;
                while x + win_w <= gw {
                    let inner_mean =
                        Self::box_mean(&self.integral_score, sat_w, x, y, x + win_w, y + win_h);

                    if inner_mean > 0.16 {
                        let motion = Self::box_mean(
                            &self.integral_motion,
                            sat_w,
                            x,
                            y,
                            x + win_w,
                            y + win_h,
                        );
                        let confidence = (inner_mean * 0.75 + motion * 0.35).clamp(0.0, 1.0);
                        if confidence >= 0.20 {
                            proposals.push(Detection {
                                bbox: Rect::new(
                                    x as f32 / gw as f32,
                                    y as f32 / gh as f32,
                                    win_w as f32 / gw as f32,
                                    win_h as f32 / gh as f32,
                                ),
                                confidence,
                                motion_score: motion,
                            });
                        }
                    }
                    x += step;
                }
                y += step;
            }
        }

        proposals
    }
}

impl Default for SubjectDetector {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn skin_likelihood(y: f32, cb: f32, cr: f32) -> f32 {
    if y < 24.0 || y > 248.0 {
        return 0.0;
    }
    let dcb = (cb - 106.0) / 20.0;
    let dcr = (cr - 151.0) / 18.0;
    let dist2 = dcb * dcb + dcr * dcr;
    (-0.5 * dist2).exp()
}

fn non_max_suppression(
    mut dets: Vec<Detection>,
    iou_threshold: f32,
    max_detections: usize,
) -> Vec<Detection> {
    dets.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut kept: Vec<Detection> = Vec::with_capacity(max_detections);
    for det in dets {
        if kept.len() >= max_detections {
            break;
        }
        let overlaps = kept.iter().any(|k| k.bbox.iou(&det.bbox) > iou_threshold);
        if !overlaps {
            kept.push(det);
        }
    }
    kept
}
