// @author kongweiguang

//! Validated copyable metadata for external color and video surfaces.

#![deny(unsafe_code)]

use super::super::SurfaceError;
use kpui_scene::SurfaceId;
use kpui_types::{DevicePx, Revision, Size};

/// Pixel storage layout exported by an external producer.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExternalSurfaceFormat {
    /// Eight-bit blue, green, red, and alpha channels.
    Bgra8Unorm,
    /// Eight-bit red, green, blue, and alpha channels.
    Rgba8Unorm,
    /// Two-plane 8-bit Y plus interleaved UV video storage.
    Nv12,
}

/// Interpretation of alpha values in imported color pixels.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExternalAlphaMode {
    /// Every pixel is fully opaque.
    Opaque,
    /// Color channels are multiplied by alpha.
    Premultiplied,
    /// Color channels are stored independently from alpha.
    Straight,
}

/// Transfer and display color encoding for an external surface.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExternalColorSpace {
    /// Standard nonlinear sRGB transfer function.
    Srgb,
    /// Linear-light sRGB primaries.
    LinearSrgb,
    /// Display P3 primaries with the standard nonlinear transfer function.
    DisplayP3,
    /// Rec. 601 video transfer and primaries.
    Bt601,
    /// Rec. 709 video transfer and primaries.
    Bt709,
    /// Rec. 2020 video transfer and primaries.
    Bt2020,
}

/// Quantization range used by the Y plane and interleaved chroma plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Nv12Range {
    /// Studio range with luma values in the nominal 16–235 interval.
    Limited,
    /// Full 0–255 luma and chroma range.
    Full,
}

/// YUV matrix coefficients used to convert NV12 pixels to RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Nv12Matrix {
    /// Rec. 601 matrix coefficients.
    Bt601,
    /// Rec. 709 matrix coefficients.
    Bt709,
    /// Rec. 2020 non-constant-luminance coefficients.
    Bt2020,
}

/// Horizontal and vertical chroma sample alignment in the source image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChromaSiting {
    /// Chroma samples are centered between luma samples.
    Centered,
    /// Chroma samples are aligned to even luma coordinates.
    CositedEven,
}

/// Explicit NV12 conversion and row-stride parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Nv12Params {
    range: Nv12Range,
    matrix: Nv12Matrix,
    chroma_siting: ChromaSiting,
    plane_strides: [u32; 2],
}

impl Nv12Params {
    /// Creates video parameters with Y and interleaved UV plane strides in bytes.
    #[must_use]
    pub const fn new(
        range: Nv12Range,
        matrix: Nv12Matrix,
        chroma_siting: ChromaSiting,
        plane_strides: [u32; 2],
    ) -> Self {
        Self {
            range,
            matrix,
            chroma_siting,
            plane_strides,
        }
    }

    /// Returns the luma and chroma quantization range.
    #[must_use]
    pub const fn range(self) -> Nv12Range {
        self.range
    }

    /// Returns the YUV-to-RGB matrix selection.
    #[must_use]
    pub const fn matrix(self) -> Nv12Matrix {
        self.matrix
    }

    /// Returns chroma sample placement.
    #[must_use]
    pub const fn chroma_siting(self) -> ChromaSiting {
        self.chroma_siting
    }

    /// Returns row strides for the Y and UV planes in bytes.
    #[must_use]
    pub const fn plane_strides(self) -> [u32; 2] {
        self.plane_strides
    }
}

/// Optional import behavior flags supplied by an external producer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExternalSurfaceCapabilities(u32);

impl ExternalSurfaceCapabilities {
    /// Producer surface can be imported from a shared native handle.
    pub const SHARED_HANDLE: u32 = 1 << 0;
    /// Producer supplies a non-blocking acquire fence.
    pub const ACQUIRE_FENCE: u32 = 1 << 1;
    /// Producer supports explicit release notification.
    pub const RELEASE_NOTIFICATION: u32 = 1 << 2;
    /// Producer supports direct native subview composition.
    pub const NATIVE_SUBVIEW: u32 = 1 << 3;

    /// Creates an empty capability set.
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    /// Adds one or more declared capability bits.
    #[must_use]
    pub const fn with_bits(mut self, bits: u32) -> Self {
        self.0 |= bits;
        self
    }

    /// Reports whether every requested capability bit is present.
    #[must_use]
    pub const fn contains(self, bits: u32) -> bool {
        self.0 & bits == bits
    }

    /// Returns the raw capability mask for backend negotiation.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }
}

/// Copyable immutable metadata validated before importing an external surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalSurfaceDesc {
    id: SurfaceId,
    extent: Size<DevicePx>,
    format: ExternalSurfaceFormat,
    alpha: ExternalAlphaMode,
    color_space: ExternalColorSpace,
    content_revision: u64,
    producer_generation: u64,
    plane_count: u8,
    capabilities: ExternalSurfaceCapabilities,
    nv12_params: Option<Nv12Params>,
}

impl ExternalSurfaceDesc {
    /// Creates a descriptor with opaque sRGB defaults and a format-derived plane count.
    #[must_use]
    pub const fn new(id: SurfaceId, extent: Size<DevicePx>, format: ExternalSurfaceFormat) -> Self {
        Self {
            id,
            extent,
            format,
            alpha: ExternalAlphaMode::Opaque,
            color_space: ExternalColorSpace::Srgb,
            content_revision: 0,
            producer_generation: 0,
            plane_count: if matches!(format, ExternalSurfaceFormat::Nv12) {
                2
            } else {
                1
            },
            capabilities: ExternalSurfaceCapabilities::new(),
            nv12_params: None,
        }
    }

    /// Sets alpha interpretation for RGB formats.
    #[must_use]
    pub const fn with_alpha(mut self, alpha: ExternalAlphaMode) -> Self {
        self.alpha = alpha;
        self
    }

    /// Sets the source color encoding.
    #[must_use]
    pub const fn with_color_space(mut self, color_space: ExternalColorSpace) -> Self {
        self.color_space = color_space;
        self
    }

    /// Sets the producer's monotonically increasing content revision.
    #[must_use]
    pub const fn with_content_revision(mut self, revision: u64) -> Self {
        self.content_revision = revision;
        self
    }

    /// Sets the producer resource generation used to reject recycled handles.
    #[must_use]
    pub const fn with_producer_generation(mut self, generation: u64) -> Self {
        self.producer_generation = generation;
        self
    }

    /// Sets the number of independently addressed image planes.
    #[must_use]
    pub const fn with_plane_count(mut self, count: u8) -> Self {
        self.plane_count = count;
        self
    }

    /// Sets import capabilities declared by the producer.
    #[must_use]
    pub const fn with_capabilities(mut self, capabilities: ExternalSurfaceCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Supplies the required conversion and stride parameters for NV12 storage.
    #[must_use]
    pub const fn with_nv12_params(mut self, params: Nv12Params) -> Self {
        self.nv12_params = Some(params);
        self
    }

    /// Validates dimensions, plane layout, and the format-specific NV12 contract.
    pub fn validate(self) -> Result<(), SurfaceError> {
        let width = self.extent.width.0;
        let height = self.extent.height.0;
        if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
            return Err(SurfaceError::InvalidDimensions);
        }
        let invalid = || SurfaceError::ImportFailed("invalid external surface descriptor");
        match self.format {
            ExternalSurfaceFormat::Bgra8Unorm | ExternalSurfaceFormat::Rgba8Unorm => {
                if self.plane_count != 1 || self.nv12_params.is_some() {
                    return Err(invalid());
                }
            }
            ExternalSurfaceFormat::Nv12 => {
                let Some(params) = self.nv12_params else {
                    return Err(invalid());
                };
                let stride_min = u32::try_from(width).map_err(|_| invalid())?;
                if self.plane_count != 2
                    || width % 2 != 0
                    || height % 2 != 0
                    || self.alpha != ExternalAlphaMode::Opaque
                    || params.plane_strides[0] < stride_min
                    || params.plane_strides[1] < stride_min
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    /// Checks that a legacy lease agrees with this registered descriptor.
    pub fn validate_lease(self, lease: &super::super::SurfaceLease) -> Result<(), SurfaceError> {
        self.validate()?;
        if lease.surface_id() != self.id
            || lease.size_px() != self.extent
            || lease.revision() != Revision(self.content_revision)
        {
            return Err(SurfaceError::ImportFailed(
                "external surface lease mismatch",
            ));
        }
        Ok(())
    }

    /// Returns the surface identity.
    #[must_use]
    pub const fn id(self) -> SurfaceId {
        self.id
    }
    /// Returns the active physical image extent.
    #[must_use]
    pub const fn extent(self) -> Size<DevicePx> {
        self.extent
    }
    /// Returns the pixel storage format.
    #[must_use]
    pub const fn format(self) -> ExternalSurfaceFormat {
        self.format
    }
    /// Returns alpha interpretation.
    #[must_use]
    pub const fn alpha(self) -> ExternalAlphaMode {
        self.alpha
    }
    /// Returns the color encoding.
    #[must_use]
    pub const fn color_space(self) -> ExternalColorSpace {
        self.color_space
    }
    /// Returns the latest content revision.
    #[must_use]
    pub const fn content_revision(self) -> u64 {
        self.content_revision
    }
    /// Returns the producer resource generation.
    #[must_use]
    pub const fn producer_generation(self) -> u64 {
        self.producer_generation
    }
    /// Returns the number of image planes.
    #[must_use]
    pub const fn plane_count(self) -> u8 {
        self.plane_count
    }
    /// Returns producer import capabilities.
    #[must_use]
    pub const fn capabilities(self) -> ExternalSurfaceCapabilities {
        self.capabilities
    }
    /// Returns NV12 conversion metadata when the format is NV12.
    #[must_use]
    pub const fn nv12_params(self) -> Option<Nv12Params> {
        self.nv12_params
    }
}
