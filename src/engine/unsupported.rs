//! Engine operations that currently depend on macOS frameworks.

use std::convert::Infallible;
use std::path::Path;

use eframe::egui::Rect;

use crate::layout::{Rotation, Rotations};
use crate::text_boxes::PageSave;

pub fn save_annotations(_path: &Path, _pages: &[PageSave]) -> Result<super::SaveOutcome, String> {
    Err("Saving annotations needs macOS".into())
}

pub fn print(_path: &Path, _rotations: &Rotations, _pages: &[PageSave]) -> Result<(), String> {
    Err("Printing needs macOS".into())
}

pub struct TextDocument {
    _none: Infallible,
}

pub struct TextPage {
    _none: Infallible,
}

impl TextDocument {
    pub fn open(_path: &Path, _rotations: &Rotations) -> Option<Self> {
        None
    }

    pub fn close(self) {
        match self._none {}
    }

    pub fn page(&self, _index: u32) -> Option<TextPage> {
        match self._none {}
    }
}

impl TextPage {
    pub fn rotation(&self) -> Rotation {
        match self._none {}
    }

    pub fn text(&self) -> Option<String> {
        match self._none {}
    }

    pub fn boxes(&self) -> (Vec<u16>, Vec<Rect>) {
        match self._none {}
    }

    pub fn char_top(&self, _index: u32) -> Option<f32> {
        match self._none {}
    }

    pub fn line_rects(&self, _start: u32, _len: u32) -> Vec<Rect> {
        match self._none {}
    }
}
