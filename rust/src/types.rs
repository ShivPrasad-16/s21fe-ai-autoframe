//! Core data types for the real-time AI auto-framing (ePTZ) engine.

/// Operating mode for the virtual PTZ auto-framer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum FramingMode {
    /// Locks onto the primary subject with tight centered headroom.
    Solo = 0,
    /// Frames all detected people together, widening up to 1.0x as needed.
    Group = 1,
    /// Presenter mode: keeps face & upper torso framed with extra gesture room.
    Presenter = 2,
}

impl FramingMode {
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::Group,
            2 => Self::Presenter,
            _ => Self::Solo,
        }
    }
}

/// Crop tightness preset (like Sony ZV-E1 / Samsung Auto Framing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum CropTightness {
    /// Tight head-and-shoulders close-up (~1.85x–2.4x zoom).
    Close = 0,
    /// Balanced medium presenter shot (~1.45x–1.9x zoom).
    Medium = 1,
    /// Wider shot with extra room to move (~1.25x–1.55x zoom).
    Wide = 2,
}

impl CropTightness {
    pub fn from_i32(value: i32) -> Self {
        match value {
            0 => Self::Close,
            2 => Self::Wide,
            _ => Self::Medium,
        }
    }
}

/// Virtual gimbal pan/tilt/zoom tracking speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum TrackingSpeed {
    /// Smooth cinematic glide (documentary / tripod feel).
    Slow = 0,
    /// Balanced Sony/Samsung presenter tracking speed.
    Medium = 1,
    /// Fast, responsive lock-on for quick movements.
    Fast = 2,
}

impl TrackingSpeed {
    pub fn from_i32(value: i32) -> Self {
        match value {
            0 => Self::Slow,
            2 => Self::Fast,
            _ => Self::Medium,
        }
    }

    /// Returns `(pan_alpha, zoom_alpha)` smoothing factors per frame.
    pub fn alphas(self) -> (f32, f32) {
        match self {
            Self::Slow => (0.07, 0.045),
            Self::Medium => (0.16, 0.09),
            Self::Fast => (0.30, 0.16),
        }
    }
}

/// Normalized `[0.0, 1.0]` axis-aligned bounding rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const FULL_FRAME: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    #[inline]
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width: width.max(0.0),
            height: height.max(0.0),
        }
    }

    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    #[inline]
    pub fn area(&self) -> f32 {
        self.width * self.height
    }

    /// Intersection-over-Union with another rectangle.
    pub fn iou(&self, other: &Self) -> f32 {
        let ix1 = self.x.max(other.x);
        let iy1 = self.y.max(other.y);
        let ix2 = self.right().min(other.right());
        let iy2 = self.bottom().min(other.bottom());

        let iw = (ix2 - ix1).max(0.0);
        let ih = (iy2 - iy1).max(0.0);
        let inter = iw * ih;
        if inter <= 0.0 {
            return 0.0;
        }
        let union = self.area() + other.area() - inter;
        if union <= 1e-6 {
            0.0
        } else {
            inter / union
        }
    }

    /// Smallest rectangle enclosing both `self` and `other`.
    pub fn union(&self, other: &Self) -> Self {
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Self::new(x1, y1, x2 - x1, y2 - y1)
    }

    /// Clamps rectangle inside `[0.0, 1.0]` while preserving its width and height.
    pub fn clamp_unit(&self) -> Self {
        let w = self.width.clamp(0.05, 1.0);
        let h = self.height.clamp(0.05, 1.0);
        let x = self.x.clamp(0.0, 1.0 - w);
        let y = self.y.clamp(0.0, 1.0 - h);
        Self {
            x,
            y,
            width: w,
            height: h,
        }
    }
}

/// Detected person/face or object in normalized `[0.0, 1.0]` upright frame coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Detection {
    pub bbox: Rect,
    pub confidence: f32,
    pub motion_score: f32,
}

/// Tunable parameters for the virtual PTZ (ePTZ) auto-framer.
#[derive(Debug, Clone, Copy)]
pub struct FramingConfig {
    pub mode: FramingMode,
    pub tightness: CropTightness,
    pub speed: TrackingSpeed,
    /// Legacy smoothing field `[0.05, 0.95]` kept for backward compatibility.
    pub smoothing: f32,
    /// Minimum virtual zoom factor (usually `1.0`).
    pub min_zoom: f32,
    /// Maximum virtual zoom factor (e.g. `2.8` for crisp ePTZ crop on 1080p/720p).
    pub max_zoom: f32,
    /// Fraction of crop height reserved above the subject's face center.
    pub headroom_ratio: f32,
    /// Normalized displacement deadzone to eliminate micro-jitter.
    pub deadzone: f32,
    /// Frames to hold last framing when subject is briefly occluded (~30fps -> 45 frames).
    pub hold_frames: u32,
}

impl Default for FramingConfig {
    fn default() -> Self {
        Self {
            mode: FramingMode::Presenter,
            tightness: CropTightness::Medium,
            speed: TrackingSpeed::Medium,
            smoothing: 0.72,
            min_zoom: 1.0,
            max_zoom: 2.8,
            headroom_ratio: 0.35,
            deadzone: 0.005,
            hold_frames: 45,
        }
    }
}

/// Output of a single auto-framing step.
#[derive(Debug, Clone)]
pub struct FramingState {
    pub crop: Rect,
    pub zoom: f32,
    pub tracking_locked: bool,
    pub process_time_us: u64,
    pub detections: Vec<Detection>,
}
