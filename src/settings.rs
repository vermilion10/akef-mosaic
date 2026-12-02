use std::path::PathBuf;

use akef_mosaic::compose::Blend;
use akef_mosaic::region::Region;
use akef_mosaic::stitcher::Params;

pub struct Settings {
    pub region: Region,
    pub params: Params,
    pub blend: Blend,
    pub auto_mask: bool,
    pub edges: bool,
    pub trim: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { region: Region::ENDFIELD, params: Params::default(), blend: Blend::Center, auto_mask: true, edges: true, trim: true }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("akef-mosaic").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if k == "auto_mask" {
                s.auto_mask = v != "false";
                continue;
            }
            if k == "edges" {
                s.edges = v != "false";
                continue;
            }
            if k == "trim" {
                s.trim = v != "false";
                continue;
            }
            if k == "blend" {
                s.blend = if v == "median" { Blend::Median } else { Blend::Center };
                continue;
            }
            let Ok(v) = v.parse::<f32>() else { continue };
            match k {
                "region_x0" => s.region.x0 = v,
                "region_y0" => s.region.y0 = v,
                "region_x1" => s.region.x1 = v,
                "region_y1" => s.region.y1 = v,
                "spacing" => s.params.spacing = v.clamp(0.1, 0.5),
                "min_score" => s.params.min_score = v.clamp(0.4, 0.98),
                _ => {}
            }
        }
        s.region = s.region.normalized();
        s
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let r = self.region;
        let blend = if self.blend == Blend::Median { "median" } else { "center" };
        let text = format!(
            "region_x0={}\nregion_y0={}\nregion_x1={}\nregion_y1={}\nspacing={}\nmin_score={}\nblend={blend}\nauto_mask={}\nedges={}\ntrim={}\n",
            r.x0, r.y0, r.x1, r.y1, self.params.spacing, self.params.min_score, self.auto_mask, self.edges, self.trim
        );
        let _ = std::fs::write(p, text);
    }
}
