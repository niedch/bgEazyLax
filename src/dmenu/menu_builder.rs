use crate::dmenu::menu_row::DMenuRow;
use std::io::{Write};

#[derive(Default)]
pub struct DMenuBuilder {
    pub prompt: Option<String>,
    pub rows: Vec<DMenuRow>,
}

impl DMenuBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    pub fn add(mut self, row: DMenuRow) -> Self {
        self.rows.push(row);
        self
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> anyhow::Result<()> {
        if let Some(prompt) = &self.prompt {
            write_field(w, "prompt", prompt)?;
        }

        for row in &self.rows {
            row.write_to(w)?;
            w.write_all(b"\n")?;
        }

        Ok(())
    }
}

fn write_field<W: Write>(w: &mut W, key: &str, val: &str) -> anyhow::Result<()> {
    w.write_all(b"\0")?;
    w.write_all(key.as_bytes())?;
    w.write_all(b"\x1f")?;
    w.write_all(val.as_bytes())?;
    w.write_all(b"\n")?;
    Ok(())
}

#[cfg(test)]
mod test {
    use core::{convert::Into};

use crate::dmenu::{menu_builder::DMenuBuilder, menu_row::DMenuRow};

    fn render(row: &DMenuBuilder) -> String {
        let mut buf = Vec::new();
        row.write_to(&mut buf).unwrap();
        String::from_utf8(buf).expect("DmenuRow must be vaild utf8")
    }

    #[test]
    fn test_rendering_simple() {
        let menu = DMenuBuilder::new()
            // .prompt("Testing")
            .add(DMenuRow::new("Testing1".into()).icon("/home/nic/Pictures/screenshot-2026-07-07_17-06-10.png"));

        let rendered = render(&menu);
        assert_eq!(rendered, "Testing1\0icon\u{1f}/home/nic/Pictures/screenshot-2026-07-07_17-06-10.png\n")
    }

    #[test]
    fn test_rendering_multiple() {
        let menu = DMenuBuilder::new()
            .add(DMenuRow::new("testing1".into()).display_text("testing1"))
            .add(DMenuRow::new("testing2".into()));

        let rendered = render(&menu);
        assert_eq!(rendered, "testing1\0display\u{1f}testing1\ntesting2\n")
    }
}
