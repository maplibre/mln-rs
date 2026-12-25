//! A panel is evaluated either to describe its current rows or to deliver one edit.
//! Only the edited row gets a scene, so building a snapshot cannot change the map.

use super::{
    CameraField, Control, ControlKind, ControlValue, LiveCamera, PlaceItem, Scene, SegmentOption, SegmentStyle,
};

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

    fn row(
        &mut self,
        id: &str,
        label: &str,
        kind: impl FnOnce() -> ControlKind,
    ) -> Option<(&ControlValue, &mut Scene<'a>)> {
        if let Some((target, value, scene)) = &mut self.edit {
            return (id == *target).then_some((value, scene));
        }
        self.rows.push(Control { id: id.to_owned(), label: label.to_owned(), kind: kind() });
        None
    }

    pub(super) fn stat(&mut self, id: &str, text: impl Into<String>) {
        self.row(id, "", || ControlKind::Stat { text: text.into() });
    }

    pub(super) fn switch(&mut self, id: &str, label: &str, current: &mut bool) -> Option<&mut Scene<'a>> {
        let (ControlValue::Bool(on), scene) = self.row(id, label, || ControlKind::Switch { value: *current })? else {
            return None;
        };
        if *current == *on {
            return None;
        }
        *current = *on;
        Some(scene)
    }

    pub(super) fn play(&mut self, id: &str, play: &str, pause: &str, playing: bool) -> Option<(bool, &mut Scene<'a>)> {
        let (ControlValue::Trigger, scene) = self.row(id, "", || ControlKind::Play {
            playing,
            play_label: play.to_owned(),
            pause_label: pause.to_owned(),
        })?
        else {
            return None;
        };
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
        let (value, scene) = self.number(id, label, range, |min, max| ControlKind::Slider {
            value: *current,
            min,
            max,
            step,
            unit: unit.to_owned(),
            display: None,
            live: None,
        })?;
        *current = value;
        Some(scene)
    }

    pub(super) fn live_slider(
        &mut self,
        id: &str,
        label: &str,
        field: CameraField,
        range: std::ops::RangeInclusive<f64>,
    ) -> Option<(f64, &mut Scene<'a>)> {
        let current = match field {
            CameraField::Pitch => self.camera.pitch,
            CameraField::Bearing => self.camera.bearing,
            CameraField::Roll => self.camera.roll,
            CameraField::Fov => self.camera.fov,
        };
        self.number(id, label, range, |min, max| ControlKind::Slider {
            value: current,
            min,
            max,
            step: 1.0,
            unit: "°".to_owned(),
            display: None,
            live: Some(field),
        })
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
        self.number(id, label, range, |min, max| ControlKind::Slider {
            value: current,
            min,
            max,
            step,
            unit: String::new(),
            display: Some(display.into()),
            live: None,
        })
    }

    fn number(
        &mut self,
        id: &str,
        label: &str,
        range: std::ops::RangeInclusive<f64>,
        kind: impl FnOnce(f64, f64) -> ControlKind,
    ) -> Option<(f64, &mut Scene<'a>)> {
        let (min, max) = range.into_inner();
        let (ControlValue::Number(v), scene) = self.row(id, label, || kind(min, max))? else { return None };
        v.is_finite().then(|| (v.max(min).min(max), scene))
    }

    pub(super) fn search(
        &mut self,
        id: &str,
        label: &str,
        current: &str,
        placeholder: &str,
    ) -> Option<(String, &mut Scene<'a>)> {
        let (ControlValue::String(v), scene) = self.row(id, label, || ControlKind::Search {
            value: current.to_owned(),
            placeholder: placeholder.to_owned(),
        })?
        else {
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
        let (ControlValue::String(v), scene) = self.row(id, label, || ControlKind::Places { items, active })? else {
            return None;
        };
        Some((v.clone(), scene))
    }

    /// Each option pairs its wire key and label with the value used by the app.
    pub(super) fn select<T: Copy + Eq>(
        &mut self,
        id: &str,
        label: &str,
        current: &mut T,
        options: &[(T, &str, &str)],
    ) -> Option<&mut Scene<'a>> {
        let (ControlValue::String(key), cx) = self.row(id, label, || ControlKind::Segmented {
            value: options.iter().find(|(v, _, _)| v == current).map_or("", |item| item.1).to_owned(),
            options: options.iter().map(|(_, key, text)| SegmentOption::new(*key, *text)).collect(),
            style: SegmentStyle::Compact,
        })?
        else {
            return None;
        };
        let next = options.iter().find(|(_, k, _)| *k == key)?.0;
        if *current == next {
            return None;
        }
        *current = next;
        Some(cx)
    }

    pub(super) fn segmented(
        &mut self,
        id: &str,
        label: &str,
        current: impl Into<String>,
        options: Vec<SegmentOption>,
    ) -> Option<(String, &mut Scene<'a>)> {
        self.choice(id, label, current.into(), options, SegmentStyle::Pills)
    }

    pub(super) fn segmented_compact(
        &mut self,
        id: &str,
        label: &str,
        current: impl Into<String>,
        options: Vec<SegmentOption>,
    ) -> Option<(String, &mut Scene<'a>)> {
        self.choice(id, label, current.into(), options, SegmentStyle::Compact)
    }

    fn choice(
        &mut self,
        id: &str,
        label: &str,
        value: String,
        options: Vec<SegmentOption>,
        style: SegmentStyle,
    ) -> Option<(String, &mut Scene<'a>)> {
        if let Some((_, ControlValue::String(v), _)) = &self.edit
            && (&value == v || !options.iter().any(|option| option.value == *v))
        {
            return None;
        }
        let (ControlValue::String(v), scene) =
            self.row(id, label, || ControlKind::Segmented { value, options, style })?
        else {
            return None;
        };
        Some((v.clone(), scene))
    }
}
