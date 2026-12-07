//! LCD themes on disk: `%APPDATA%\trcc-rs\lcd-themes-<w>x<h>.json` holds the user's saved
//! themes and the theme being edited, so both survive a restart. One file per panel size,
//! because element positions are in device pixels.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::LcdTheme;

#[derive(Serialize, Deserialize, Default)]
pub struct Saved {
    pub themes: Vec<LcdTheme>,
    pub working: Option<LcdTheme>,
    /// Name of the theme last applied.
    pub current: Option<String>,
}

fn path(w: u32, h: u32) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("trcc-rs");
    Some(dir.join(format!("lcd-themes-{w}x{h}.json")))
}

pub fn load(w: u32, h: u32) -> Saved {
    let Some(p) = path(w, h) else { return Saved::default() };
    match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            log::warn!("{}: {e}; starting fresh", p.display());
            Saved::default()
        }),
        Err(_) => Saved::default(),
    }
}

/// Written to a temporary file first, so a crash mid-write keeps the previous version.
pub fn save(w: u32, h: u32, s: &Saved) {
    let Some(p) = path(w, h) else { return };
    let r = (|| {
        std::fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, &p)
    })();
    if let Err(e) = r {
        log::warn!("cannot save {}: {e}", p.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{sample_themes, Align, ElementKind, Font};

    #[test]
    fn round_trips_styled_theme() {
        let mut t = sample_themes(320., 240.).remove(2);
        t.elements[0].font = Font::Consolas;
        t.elements[0].align = Align::Right;
        t.elements[0].label = "CPU ".into();
        t.elements[0].kind = ElementKind::Text("hi".into());
        t.bg_image = Some(r"C:\x.png".into());
        let s = Saved {
            themes: vec![t.clone()],
            working: Some(t.clone()),
            current: Some("Theme3".into()),
        };
        let back: Saved = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.themes, vec![t.clone()]);
        assert_eq!(back.working, Some(t));
        assert_eq!(back.current.as_deref(), Some("Theme3"));
    }

    #[test]
    fn old_files_without_style_fields_still_load() {
        let json = r#"{"themes":[],"working":{"name":"A","bg":[0,1],"bg_image":null,"bg_video":null,
            "elements":[{"kind":"Time","x":1.0,"y":2.0,"size":12.0,"color":16777215}],"user":true},
            "current":null}"#;
        let s: Saved = serde_json::from_str(json).unwrap();
        let el = &s.working.unwrap().elements[0];
        assert!(el.unit && !el.bold && el.align == Align::Center);
    }

    #[test]
    fn element_text_label_unit_and_formats() {
        use crate::model::{OverlayElement, Sensor};
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 7, 21, 5, 9).unwrap();
        let s = Sensor {
            id: 0,
            category: crate::model::Category::Cpu,
            label: "TEMP".into(),
            unit: "°C",
            value: 52.4,
            max: 100.,
            history: vec![],
        };
        let mut m = OverlayElement::new(ElementKind::Metric(0), 0., 0., 10., 0);
        m.label = "CPU ".into();
        assert_eq!(m.text(Some(&s), &now), "CPU 52°C");
        m.unit = false;
        assert_eq!(m.text(Some(&s), &now), "CPU 52");
        assert_eq!(m.text(None, &now), "CPU --");
        let mut t = OverlayElement::new(ElementKind::Time, 0., 0., 10., 0);
        assert_eq!(t.text(None, &now), "21:05");
        t.format = 1;
        assert_eq!(t.text(None, &now), "09:05 PM");
        let mut d = OverlayElement::new(ElementKind::Date, 0., 0., 10., 0);
        d.format = 3;
        assert_eq!(d.text(None, &now), "07/12/2026");
        d.format = 99; // out of range falls back to the first format
        assert_eq!(d.text(None, &now), "12/07");
    }
}
