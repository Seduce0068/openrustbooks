//! Android 15+ edge-to-edge `WindowInsets` safe-area padding boundary.
//!
//! The Android host reads edge-to-edge insets through JNI and passes raw
//! pixel values into [`WindowInsets::from_raw`]. Layout code consumes the
//! validated [`WindowInsets`] padding (or its logical-pixel conversion) and
//! uses [`WindowInsets::content_size`] to reject insets that would consume
//! the entire viewport. Everything here is UI- and JNI-free so host tests cover
//! the contract without an Android device.

use std::fmt;

/// Raw insets as delivered by Android `WindowInsets` getters in physical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawWindowInsets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Validated safe-area padding in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowInsets {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

/// Alias used by layout code that names the validated padding explicitly.
pub type SafeAreaPadding = WindowInsets;

/// Viewport size in the same units as the validated insets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsetsError {
    NegativeEdge {
        edge: &'static str,
        value: i32,
    },
    InsetsExceedViewport {
        horizontal: u32,
        vertical: u32,
        viewport_width: u32,
        viewport_height: u32,
    },
    InvalidDensity,
    Overflow,
}

impl fmt::Display for InsetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NegativeEdge { edge, value } => {
                write!(f, "negative WindowInsets {edge} value: {value}")
            }
            Self::InsetsExceedViewport {
                horizontal,
                vertical,
                viewport_width,
                viewport_height,
            } => write!(
                f,
                "WindowInsets ({horizontal}x{vertical}) exceed viewport {viewport_width}x{viewport_height}"
            ),
            Self::InvalidDensity => write!(f, "density must be finite and greater than zero"),
            Self::Overflow => write!(f, "WindowInsets conversion overflowed u32"),
        }
    }
}

impl std::error::Error for InsetsError {}

impl WindowInsets {
    pub const ZERO: Self = Self {
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
    };

    pub const fn new(top: u32, bottom: u32, left: u32, right: u32) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }

    /// Convert raw Android getters, rejecting negative values fail-closed.
    pub fn from_raw(raw: RawWindowInsets) -> Result<Self, InsetsError> {
        Ok(Self {
            top: non_negative(raw.top, "top")?,
            bottom: non_negative(raw.bottom, "bottom")?,
            left: non_negative(raw.left, "left")?,
            right: non_negative(raw.right, "right")?,
        })
    }

    pub fn horizontal(self) -> u32 {
        self.left.saturating_add(self.right)
    }

    pub fn vertical(self) -> u32 {
        self.top.saturating_add(self.bottom)
    }

    /// Validate that the insets leave a non-empty content area.
    pub fn validate_for_viewport(self, viewport: ViewportSize) -> Result<Self, InsetsError> {
        let horizontal = self.horizontal();
        let vertical = self.vertical();
        if horizontal >= viewport.width || vertical >= viewport.height {
            return Err(InsetsError::InsetsExceedViewport {
                horizontal,
                vertical,
                viewport_width: viewport.width,
                viewport_height: viewport.height,
            });
        }
        Ok(self)
    }

    /// Compute the safe content width, failing closed if padding consumes it.
    pub fn content_width(self, viewport_width: u32) -> Result<u32, InsetsError> {
        let horizontal = self.horizontal();
        if horizontal >= viewport_width {
            return Err(InsetsError::InsetsExceedViewport {
                horizontal,
                vertical: 0,
                viewport_width,
                viewport_height: u32::MAX,
            });
        }
        Ok(viewport_width - horizontal)
    }

    /// Compute the safe content height, failing closed if padding consumes it.
    pub fn content_height(self, viewport_height: u32) -> Result<u32, InsetsError> {
        let vertical = self.vertical();
        if vertical >= viewport_height {
            return Err(InsetsError::InsetsExceedViewport {
                horizontal: 0,
                vertical,
                viewport_width: u32::MAX,
                viewport_height,
            });
        }
        Ok(viewport_height - vertical)
    }

    /// Compute the safe content area after validating both axes.
    pub fn content_size(self, viewport: ViewportSize) -> Result<ViewportSize, InsetsError> {
        self.validate_for_viewport(viewport)?;
        Ok(ViewportSize {
            width: viewport.width - self.horizontal(),
            height: viewport.height - self.vertical(),
        })
    }

    /// Convert physical-pixel insets into logical pixels, rounding up.
    pub fn to_logical_pixels(self, density: f32) -> Result<Self, InsetsError> {
        if !density.is_finite() || density <= 0.0 {
            return Err(InsetsError::InvalidDensity);
        }
        let convert = |value: u32| -> Result<u32, InsetsError> {
            let logical = (f64::from(value) / f64::from(density)).ceil();
            if logical > f64::from(u32::MAX) {
                return Err(InsetsError::Overflow);
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(logical as u32)
        };
        Ok(Self {
            top: convert(self.top)?,
            bottom: convert(self.bottom)?,
            left: convert(self.left)?,
            right: convert(self.right)?,
        })
    }
}

fn non_negative(value: i32, edge: &'static str) -> Result<u32, InsetsError> {
    u32::try_from(value).map_err(|_| InsetsError::NegativeEdge { edge, value })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_insets_convert_and_preserve_all_edges() {
        let raw = RawWindowInsets {
            left: 12,
            top: 40,
            right: 8,
            bottom: 24,
        };
        let insets = WindowInsets::from_raw(raw).expect("valid raw insets");
        assert_eq!(insets, WindowInsets::new(40, 24, 12, 8));
        assert_eq!(insets.left, 12);
        assert_eq!(insets.top, 40);
        assert_eq!(insets.right, 8);
        assert_eq!(insets.bottom, 24);
        assert_eq!(insets.horizontal(), 20);
        assert_eq!(insets.vertical(), 64);
        assert_eq!(WindowInsets::ZERO, WindowInsets::default());
    }

    #[test]
    fn negative_raw_values_are_rejected() {
        let negative = RawWindowInsets {
            left: 0,
            top: -1,
            right: 0,
            bottom: 0,
        };
        assert!(matches!(
            WindowInsets::from_raw(negative),
            Err(InsetsError::NegativeEdge {
                edge: "top",
                value: -1
            })
        ));
        let negative_bottom = RawWindowInsets {
            bottom: -5,
            ..RawWindowInsets::default()
        };
        assert!(matches!(
            WindowInsets::from_raw(negative_bottom),
            Err(InsetsError::NegativeEdge {
                edge: "bottom",
                value: -5
            })
        ));
    }

    #[test]
    fn viewport_validation_and_content_size_fail_closed() {
        let viewport = ViewportSize {
            width: 800,
            height: 600,
        };
        let insets = WindowInsets::new(40, 48, 20, 16);
        assert_eq!(
            insets.content_size(viewport),
            Ok(ViewportSize {
                width: 764,
                height: 512
            })
        );
        assert_eq!(insets.content_width(800), Ok(764));
        assert_eq!(insets.content_height(600), Ok(512));
        assert_eq!(insets.validate_for_viewport(viewport), Ok(insets));

        let aggressive = WindowInsets::new(400, 400, 400, 400);
        assert!(matches!(
            aggressive.content_size(viewport),
            Err(InsetsError::InsetsExceedViewport { .. })
        ));
        assert!(aggressive.validate_for_viewport(viewport).is_err());
        assert!(
            WindowInsets::new(0, 0, 400, 400)
                .content_width(800)
                .is_err()
        );
        assert_eq!(WindowInsets::new(0, 0, 400, 399).content_width(800), Ok(1));
        assert!(
            WindowInsets::new(u32::MAX, u32::MAX, 0, 0)
                .content_height(1)
                .is_err()
        );
    }

    #[test]
    fn logical_pixel_conversion_rejects_invalid_density_and_rounds_up() {
        let insets = WindowInsets::new(3, 5, 0, 7);
        assert_eq!(
            insets.to_logical_pixels(2.0),
            Ok(WindowInsets::new(2, 3, 0, 4))
        );
        assert_eq!(
            insets.to_logical_pixels(1.0),
            Ok(WindowInsets::new(3, 5, 0, 7))
        );
        assert_eq!(
            insets.to_logical_pixels(0.0),
            Err(InsetsError::InvalidDensity)
        );
        assert_eq!(
            insets.to_logical_pixels(f32::NAN),
            Err(InsetsError::InvalidDensity)
        );
        assert_eq!(
            insets.to_logical_pixels(f32::INFINITY),
            Err(InsetsError::InvalidDensity)
        );
    }
}
