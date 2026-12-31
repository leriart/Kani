// SPDX-License-Identifier: AGPL-3.0-only
//! Custom asset, image and font provider registry.
//!
//! Providers are queried by URI (for example `kani://wallpaper.png`) and let
//! an embedding application serve generated images, bundled fonts or arbitrary
//! assets without exposing files to the QML runtime.

use kani_render::ImageData;

/// Custom image source.
pub trait ImageProvider: Send {
    fn provide_image(&mut self, uri: &str) -> Option<ImageData>;
}

/// Custom font source returning raw font file bytes.
pub trait FontProvider: Send {
    fn provide_font(&mut self, uri: &str) -> Option<Vec<u8>>;
}

/// Generic raw asset source.
pub trait AssetProvider: Send {
    fn provide_asset(&mut self, uri: &str) -> Option<Vec<u8>>;
}

/// Registry of asset providers consulted in registration order.
#[derive(Default)]
pub struct AssetRegistry {
    image_providers: Vec<Box<dyn ImageProvider>>,
    font_providers: Vec<Box<dyn FontProvider>>,
    asset_providers: Vec<Box<dyn AssetProvider>>,
}

impl AssetRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_image_provider(&mut self, provider: Box<dyn ImageProvider>) {
        self.image_providers.push(provider);
    }

    pub fn register_font_provider(&mut self, provider: Box<dyn FontProvider>) {
        self.font_providers.push(provider);
    }

    pub fn register_asset_provider(&mut self, provider: Box<dyn AssetProvider>) {
        self.asset_providers.push(provider);
    }

    pub fn resolve_image(&mut self, uri: &str) -> Option<ImageData> {
        self.image_providers
            .iter_mut()
            .find_map(|provider| provider.provide_image(uri))
    }

    pub fn resolve_font(&mut self, uri: &str) -> Option<Vec<u8>> {
        self.font_providers
            .iter_mut()
            .find_map(|provider| provider.provide_font(uri))
    }

    pub fn resolve_asset(&mut self, uri: &str) -> Option<Vec<u8>> {
        self.asset_providers
            .iter_mut()
            .find_map(|provider| provider.provide_asset(uri))
    }

    pub fn image_provider_count(&self) -> usize {
        self.image_providers.len()
    }

    pub fn font_provider_count(&self) -> usize {
        self.font_providers.len()
    }

    pub fn asset_provider_count(&self) -> usize {
        self.asset_providers.len()
    }
}
