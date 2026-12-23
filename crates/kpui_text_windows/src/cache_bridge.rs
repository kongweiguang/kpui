// @author kongweiguang

//! DirectWrite backend integration with the shared revisioned layout cache.

use crate::com::{self, ComPtr, CoreInterfaces, vtables::*};
use crate::raster;
use crate::shaper;
use crate::{
    GlyphRasterRequest, ParagraphLayout, ParagraphRequest, TextBackend, TextError, TextProfile,
};
use kpui_text::{
    FontResourceLease, GlyphKeyLease, GlyphRasterKey, RunFontBinding, TextLayoutCache,
    TextMemoryController,
};
use kpui_types::{GlyphCacheId, Revision};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};

const MAX_GLYPH_DESCRIPTORS: usize = 16_384;

/// Native DirectWrite backend with revision-aware shaping and on-demand rasterization.
pub struct DirectWriteBackend {
    pub(crate) inner: Option<Arc<BackendInner>>,
}

impl std::fmt::Debug for DirectWriteBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DirectWriteBackend")
            .field("available", &self.inner.is_some())
            .finish()
    }
}

impl Default for DirectWriteBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectWriteBackend {
    /// Creates the Windows DirectWrite backend; failures are reported by later backend calls.
    #[must_use]
    pub fn new() -> Self {
        Self::try_new().unwrap_or_else(|_| Self { inner: None })
    }

    /// Creates a backend and returns a setup error when DirectWrite is unavailable.
    pub fn try_new() -> Result<Self, TextError> {
        Ok(Self {
            inner: Some(Arc::new(BackendInner::new()?)),
        })
    }

    /// Refreshes installed fonts and advances the generation used by shaping and negative lookups.
    pub fn notify_font_collection_changed(&self) -> Result<Revision, TextError> {
        self.inner
            .as_ref()
            .ok_or(TextError::BackendUnavailable)?
            .refresh_fonts()
    }
}

impl TextBackend for DirectWriteBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::Native
    }

    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        let inner = self.inner.as_ref().ok_or(TextError::BackendUnavailable)?;
        for _ in 0..=1 {
            let revision = inner.controller.font_revision();
            let shaped = inner.cache.get_or_shape_with_reservation(
                request,
                revision,
                |font_revision, builder| {
                    let snapshot = inner.font_snapshot();
                    if snapshot.revision != font_revision {
                        return Err(TextError::StaleFontRevision);
                    }
                    shaper::shape_paragraph(inner, &snapshot, request, font_revision, builder)
                },
            );
            match shaped {
                Err(TextError::StaleFontRevision) => continue,
                result => return result,
            }
        }
        Err(TextError::StaleFontRevision)
    }

    fn rasterize(&self, request: &GlyphRasterRequest) -> Result<crate::GlyphBitmap, TextError> {
        let inner = self.inner.as_ref().ok_or(TextError::BackendUnavailable)?;
        raster::rasterize(inner, request)
    }
}

/// COM font objects copied under the font-state lock and used after that lock is released.
#[derive(Debug)]
pub(crate) struct FontSnapshot {
    pub(crate) revision: Revision,
    pub(crate) collection: ComPtr<IDWriteFontCollection>,
    pub(crate) fallback: ComPtr<IDWriteFontFallback>,
}

/// Cached glyph descriptor owns the exact face and placement data needed by rasterization.
#[derive(Debug)]
pub(crate) struct GlyphRunDescriptor {
    pub(crate) resource: FontResourceLease,
    pub(crate) binding: RunFontBinding,
    pub(crate) key_lease: Option<GlyphKeyLease>,
    pub(crate) glyph_id: u16,
    pub(crate) font_em_size: f32,
    pub(crate) scale: f32,
    pub(crate) ink_bounds: kpui_types::Rect<kpui_types::Px>,
}

#[derive(Debug, Default)]
struct DescriptorCache {
    entries: HashMap<GlyphCacheId, Arc<GlyphRunDescriptor>>,
    order: VecDeque<GlyphCacheId>,
}

/// Shared backend state; COM shaping always starts after these short locks are released.
#[derive(Debug)]
pub(crate) struct BackendInner {
    pub(crate) factory: ComPtr<IDWriteFactory>,
    pub(crate) analyzer: ComPtr<IDWriteTextAnalyzer1>,
    pub(crate) controller: TextMemoryController,
    pub(crate) cache: TextLayoutCache,
    pub(crate) registry: kpui_text::GlyphKeyRegistry,
    fonts: RwLock<Arc<FontSnapshot>>,
    font_factory: ComPtr<IDWriteFactory2>,
    descriptors: Mutex<DescriptorCache>,
    refresh_gate: Mutex<()>,
}

impl BackendInner {
    fn new() -> Result<Self, TextError> {
        let CoreInterfaces {
            factory,
            factory2,
            analyzer,
            fallback,
            collection,
        } = com::create_core()?;
        let controller = TextMemoryController::new();
        let fonts = Arc::new(FontSnapshot {
            revision: controller.font_revision(),
            collection,
            fallback,
        });
        Ok(Self {
            factory,
            analyzer,
            cache: TextLayoutCache::new(controller.clone()),
            controller,
            registry: kpui_text::GlyphKeyRegistry::default(),
            fonts: RwLock::new(fonts),
            font_factory: factory2,
            descriptors: Mutex::new(DescriptorCache::default()),
            refresh_gate: Mutex::new(()),
        })
    }

    /// Clones the current font snapshot and releases the lock before any DirectWrite call.
    pub(crate) fn font_snapshot(&self) -> Arc<FontSnapshot> {
        self.fonts
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Builds the replacement COM snapshot before publishing its new monotonic generation.
    fn refresh_fonts(&self) -> Result<Revision, TextError> {
        let _refresh = self
            .refresh_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let collection = com::get_system_fonts(&self.factory, true)?;
        let fallback = com::get_system_fallback(&self.font_factory)?;
        let mut current = self
            .fonts
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let revision = self.controller.advance_font_revision();
        *current = Arc::new(FontSnapshot {
            revision,
            collection,
            fallback,
        });
        Ok(revision)
    }

    /// Interns a complete raster identity and retains its native face descriptor in a bounded LRU.
    pub(crate) fn intern_descriptor(
        &self,
        key: GlyphRasterKey,
        mut descriptor: GlyphRunDescriptor,
    ) -> Result<GlyphKeyLease, TextError> {
        let key_lease = self.registry.intern_lease(&key)?;
        let id = key_lease.glyph_id();
        if !id.is_defined() {
            return Err(TextError::BudgetExhausted);
        }
        descriptor.key_lease = Some(key_lease.clone());
        let mut cache = self
            .descriptors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.entries.insert(id, Arc::new(descriptor));
        if let Some(index) = cache.order.iter().position(|known| *known == id) {
            cache.order.remove(index);
        }
        cache.order.push_back(id);
        while cache.order.len() > MAX_GLYPH_DESCRIPTORS {
            if let Some(oldest) = cache.order.pop_front() {
                cache.entries.remove(&oldest);
            }
        }
        Ok(key_lease)
    }

    /// Clones the descriptor owner while releasing the map lock before native raster calls.
    pub(crate) fn descriptor(&self, id: GlyphCacheId) -> Option<Arc<GlyphRunDescriptor>> {
        let mut cache = self
            .descriptors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let descriptor = cache.entries.get(&id).cloned();
        if descriptor.is_some() {
            if let Some(index) = cache.order.iter().position(|known| *known == id) {
                cache.order.remove(index);
            }
            cache.order.push_back(id);
        }
        descriptor
    }
}
