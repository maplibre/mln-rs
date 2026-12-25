//! A panel is evaluated either to describe its current rows or to deliver one edit.
//! Only the edited row gets a scene, so building a snapshot cannot change the map.

use super::{Control, ControlValue, LiveCamera, PlaceItem, Scene, SegmentOption};

pub(super) struct Ui<'a> {
    pub(super) camera: LiveCamera,
    rows: Vec<Control>,
    edit: Option<(&'a str, ControlValue, Scene<'a>)>,
}

impl<'a> Ui<'a> {
    pub(super) fn describe(camera: LiveCamera) -> Self {
        Self { camera, rows: Vec::new(), edit: None }
    }

    pub(super) fn edit(camera: LiveCamera, id: &'a str, value: ControlValue, scene: Scene<'a>) -> Self {
        Self { camera, rows: Vec::new(), edit: Some((id, value, scene)) }
    }

    pub(super) fn rows(self) -> Vec<Control> {
        self.rows
    }

    fn row(&mut self, control: Control) -> Option<(&ControlValue, &mut Scene<'a>)> {
        if let Some((id, value, scene)) = &mut self.edit {
            return (control.id == *id).then_some((value, scene));
        }
        self.rows.push(control);
        None
    }

    pub(super) fn stat(&mut self, id: &str, text: impl Into<String>) {
        if self.edit.is_none() {
            self.rows.push(Control::stat(id, text));
        }
    }

    pub(super) fn switch(&mut self, id: &str, label: &str, current: &mut bool) -> Option<&mut Scene<'a>> {
        let (ControlValue::Bool(on), scene) = self.row(Control::switch(id, label, *current))? else { return None };
        if *current == *on {
            return None;
        }
        *current = *on;
        Some(scene)
    }

    pub(super) fn play(&mut self, id: &str, play: &str, pause: &str, playing: bool) -> Option<(bool, &mut Scene<'a>)> {
        let (ControlValue::Trigger, scene) = self.row(Control::play(id, play, pause, playing))? else { return None };
        Some((!playing, scene))
    }

    pub(super) fn slider(
        &mut self,
        id: &str,
        label: &str,
        current: &mut f64,
        range: std::ops::RangeInclusive<f64>,
        step: f64,
        unit: &str,
    ) -> Option<&mut Scene<'a>> {
        let (min, max) = range.into_inner();
        let (value, scene) = self.number(Control::slider(id, label, *current, min, max, step, unit), min, max)?;
        *current = value;
        Some(scene)
    }

    pub(super) fn slider_display(
        &mut self,
        id: &str,
        label: &str,
        current: f64,
        range: std::ops::RangeInclusive<f64>,
        step: f64,
        display: impl Into<String>,
    ) -> Option<(f64, &mut Scene<'a>)> {
        let (min, max) = range.into_inner();
        self.number(Control::slider_display(id, label, current, min, max, step, display), min, max)
    }

    fn number(&mut self, control: Control, min: f64, max: f64) -> Option<(f64, &mut Scene<'a>)> {
        let (ControlValue::Number(v), scene) = self.row(control)? else { return None };
        v.is_finite().then(|| (v.max(min).min(max), scene))
    }

    pub(super) fn search(
        &mut self,
        id: &str,
        label: &str,
        current: &str,
        placeholder: &str,
    ) -> Option<(String, &mut Scene<'a>)> {
        let (ControlValue::String(v), scene) = self.row(Control::search(id, label, current, placeholder))? else {
            return None;
        };
        Some((v.clone(), scene))
    }

    pub(super) fn places(
        &mut self,
        id: &str,
        label: &str,
        items: Vec<PlaceItem>,
        active: Option<String>,
    ) -> Option<(String, &mut Scene<'a>)> {
        if let Some((_, ControlValue::String(v), _)) = &self.edit
            && !items.iter().any(|item| item.id == *v)
        {
            return None;
        }
        let (ControlValue::String(v), scene) = self.row(Control::places(id, label, items, active))? else {
            return None;
        };
        Some((v.clone(), scene))
    }

    pub(super) fn segmented(
        &mut self,
        id: &str,
        label: &str,
        current: impl Into<String>,
        options: Vec<SegmentOption>,
    ) -> Option<(String, &mut Scene<'a>)> {
        self.choice(Control::segmented(id, label, current, options))
    }

    pub(super) fn segmented_compact(
        &mut self,
        id: &str,
        label: &str,
        current: impl Into<String>,
        options: Vec<SegmentOption>,
    ) -> Option<(String, &mut Scene<'a>)> {
        self.choice(Control::segmented_compact(id, label, current, options))
    }

    fn choice(&mut self, control: Control) -> Option<(String, &mut Scene<'a>)> {
        if let Some((_, ControlValue::String(v), _)) = &self.edit
            && let super::ControlKind::Segmented { options, value, .. } = &control.kind
            && (value == v || !options.iter().any(|option| option.value == *v))
        {
            return None;
        }
        let (ControlValue::String(v), scene) = self.row(control)? else { return None };
        Some((v.clone(), scene))
    }
}
