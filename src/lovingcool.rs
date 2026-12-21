// LOVINGCOOL firmware can wrap its properties in a device-info envelope.
use crate::model::Profile;
use anyhow::{Result, ensure};
use serde_json::Value;

#[derive(Debug)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub angle: u16,
    pub version: f32,
    pub model: String,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}

impl Info {
    pub fn parse(reply: &Value) -> Result<Self> {
        let fields = reply.get("data").unwrap_or(reply);
        let dimension = |name: &str| -> Result<u32> {
            let n = number(&fields[name]).unwrap_or(0.);
            ensure!(
                (64.0..=4096.0).contains(&n) && n.fract() == 0.0,
                "LOVINGCOOL returned missing or invalid LCD {name}"
            );
            Ok(n as u32)
        };
        let width = dimension("width")?;
        let mut height = dimension("height")?;
        if fields["version"] == "Ver1.0" && (width, height) == (480, 320) {
            height = 340;
        }
        let angle = match number(&fields["angle"]) {
            Some(90.0) => 90,
            Some(270.0) => 270,
            _ => 0,
        };
        let version = number(&fields["version"])
            .filter(|n| n.is_finite())
            .unwrap_or_default() as f32;
        let model = fields["model"].as_str().unwrap_or_default().to_owned();
        Ok(Self {
            width,
            height,
            angle,
            version,
            model,
        })
    }
    pub fn size(&self, p: &Profile) -> Result<(u32, u32)> {
        let (w, h) = (self.width, self.height);
        // Only the built-in wildcard is adaptive. Custom profiles are explicit.
        if p.pid.is_none() {
            return Ok((w, h));
        }
        ensure!(
            (p.width, p.height) == (w, h) || (p.width, p.height) == (h, w),
            "Device reports {w} × {h}. Check the LCD profile"
        );
        Ok((p.width, p.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn nested_device_info_overrides_builtin() {
        let reply = json!({"cmd":"info","data":{"width":480,"height":480,"model":"TXW818-ST7701S-4.0inch","version":"3.1","angle":270}});
        let info = Info::parse(&reply).unwrap();
        let mut p = Profile::builtins().remove(0);
        assert_eq!(info.size(&p).unwrap(), (480, 480));
        assert_eq!(info.angle, 270);
        assert_eq!(info.version, 3.1);
        assert!(info.model.starts_with("TXW818"));
        p.pid = Some(10);
        assert!(info.size(&p).is_err());
    }
    #[test]
    fn flat_and_numeric_string_fields() {
        let info = Info::parse(&json!({"width":"2400.0","height":1080,"angle":"90","version":2.8}))
            .unwrap();
        assert_eq!((info.width, info.height, info.angle), (2400, 1080, 90));
        assert_eq!(info.version, 2.8);
    }
    #[test]
    fn missing_and_malformed_dimensions_are_identified() {
        for v in [
            json!(null),
            json!("abc"),
            json!(0),
            json!(480.5),
            json!(99999),
        ] {
            let err = Info::parse(&json!({"data":{"width":v,"height":480}})).unwrap_err();
            assert!(err.to_string().contains("LCD width"));
        }
    }
}
