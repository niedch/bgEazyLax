use std::io::Write;

#[derive(Debug, Default)]
pub struct DMenuRow {
    pub text: String,
    pub display_text: Option<String>,
    pub icon: Option<String>,
}

impl DMenuRow {
    pub fn new(text: String) -> Self {
        Self {
            text,
            ..Default::default()
        }
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn display_text(mut self, display_text: impl Into<String>) -> Self {
        self.display_text = Some(display_text.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> anyhow::Result<()> {
        w.write_all(self.text.as_bytes())?;

        let fields = [
            self.icon.as_deref().map(|v| ("icon", v)),
            self.display_text.as_deref().map(|v| ("display", v)),
        ];

        for (i, (key, val)) in fields.into_iter().flatten().enumerate() {
            w.write_all(if i == 0 { b"\0" } else { b"\x1f" })?;
            w.write_all(key.as_bytes())?;
            w.write_all(b"\x1f")?;
            w.write_all(val.as_bytes())?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod test {
    use crate::dmenu::menu_row::DMenuRow;
    use core::convert::Into;

    fn render(row: &DMenuRow) -> String {
        let mut buf = Vec::new();
        row.write_to(&mut buf).unwrap();
        String::from_utf8(buf).expect("DmenuRow must be vaild utf8")
    }

    #[test]
    fn test_rendering_simple() {
        let row = DMenuRow::new("sometest".into());

        let rendered = render(&row);
        assert_eq!(rendered, "sometest")
    }

    #[test]
    fn test_rendering() {
        let row = DMenuRow::new("sometest".into())
            .display_text("Some Display");

        let rendered = render(&row);
        assert_eq!(rendered, "sometest\0display\u{1f}Some Display")
    }

    #[test]
    fn test_rendering_with_icon() {
        let row = DMenuRow::new("sometest".into())
            .display_text("someDisplay")
            .icon("/home/testing/Pictures/bg");

        let rendered = render(&row);
        assert_eq!(
            rendered,
            "sometest\0icon\u{1f}/home/testing/Pictures/bg\u{1f}display\u{1f}someDisplay"
        )
    }
}
