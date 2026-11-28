//! Saving and restoring whatever the user had on the clipboard around a paste or a copy.

use arboard::{Clipboard, ImageData};
use std::path::PathBuf;

/// The clipboard content as it was before we borrowed the clipboard.
#[derive(Debug)]
pub(crate) enum Saved {
    Text(String),
    /// Rich text, with the plain-text version apps fall back to.
    Html { html: String, plain: Option<String> },
    Image(ImageData<'static>),
    Files(Vec<PathBuf>),
    /// Empty, or a format arboard can't read (and so can't put back): leave the clipboard alone.
    Unreadable,
}

/// The reads saving needs, so the choice of kind can be tested without a real clipboard.
pub(crate) trait Read {
    fn files(&mut self) -> Option<Vec<PathBuf>>;
    fn html(&mut self) -> Option<String>;
    fn text(&mut self) -> Option<String>;
    fn image(&mut self) -> Option<ImageData<'static>>;
}

impl Read for Clipboard {
    fn files(&mut self) -> Option<Vec<PathBuf>> {
        self.get().file_list().ok()
    }
    fn html(&mut self) -> Option<String> {
        self.get().html().ok()
    }
    fn text(&mut self) -> Option<String> {
        self.get_text().ok()
    }
    fn image(&mut self) -> Option<ImageData<'static>> {
        self.get_image().ok()
    }
}

impl Saved {
    /// Reads the richest kind arboard can put back. Files win (a file copy also carries their
    /// names as text); HTML that comes with real text wins over a picture (copied cells or a
    /// document also carry a rendering of it), a picture wins over bare HTML (a copied web image).
    pub(crate) fn read(c: &mut impl Read) -> Saved {
        if let Some(files) = c.files().filter(|f| !f.is_empty()) {
            return Saved::Files(files);
        }
        let text = c.text();
        let html = c.html().filter(|h| !h.trim().is_empty());
        let has_text = text.as_deref().is_some_and(|t| !t.trim().is_empty());
        if let (Some(html), true) = (&html, has_text) {
            return Saved::Html { html: html.clone(), plain: text };
        }
        if let Some(image) = c.image() {
            return Saved::Image(image);
        }
        match (html, text) {
            (Some(html), plain) => Saved::Html { html, plain },
            (None, Some(text)) => Saved::Text(text),
            (None, None) => Saved::Unreadable,
        }
    }

    /// True when the content can be put back, so the clipboard may be overwritten meanwhile.
    pub(crate) fn restorable(&self) -> bool {
        !matches!(self, Saved::Unreadable)
    }

    /// Puts the saved content back; does nothing for `Unreadable`.
    pub(crate) fn restore(self, c: &mut Clipboard) {
        let _ = match self {
            Saved::Text(text) => c.set_text(text),
            Saved::Html { html, plain } => c.set_html(html, plain),
            Saved::Image(image) => c.set_image(image),
            Saved::Files(files) => c.set().file_list(&files),
            Saved::Unreadable => Ok(()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[derive(Default)]
    struct Fake {
        files: Option<Vec<PathBuf>>,
        html: Option<String>,
        text: Option<String>,
        image: bool,
        image_reads: usize,
    }

    impl Read for Fake {
        fn files(&mut self) -> Option<Vec<PathBuf>> {
            self.files.clone()
        }
        fn html(&mut self) -> Option<String> {
            self.html.clone()
        }
        fn text(&mut self) -> Option<String> {
            self.text.clone()
        }
        fn image(&mut self) -> Option<ImageData<'static>> {
            self.image_reads += 1;
            self.image.then(pixel)
        }
    }

    fn pixel() -> ImageData<'static> {
        ImageData { width: 1, height: 1, bytes: Cow::Owned(vec![1, 2, 3, 255]) }
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn plain_text_is_saved_as_text() {
        let mut c = Fake { text: s("hello"), ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Text(t) if t == "hello"));
    }

    #[test]
    fn files_win_over_their_names_as_text() {
        let files = vec![PathBuf::from("/tmp/a.png")];
        let mut c = Fake { files: Some(files.clone()), text: s("a.png"), image: true, ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Files(f) if f == files));
    }

    #[test]
    fn empty_file_list_is_ignored() {
        let mut c = Fake { files: Some(vec![]), text: s("x"), ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Text(t) if t == "x"));
    }

    #[test]
    fn rich_text_keeps_html_and_plain_fallback_without_decoding_the_picture() {
        let mut c = Fake { html: s("<b>hi</b>"), text: s("hi"), image: true, ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Html { html, plain } if html == "<b>hi</b>" && plain == s("hi")));
        assert_eq!(c.image_reads, 0);
    }

    #[test]
    fn image_is_saved() {
        let mut c = Fake { image: true, ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Image(i) if i.bytes == pixel().bytes));
    }

    #[test]
    fn copied_web_image_prefers_pixels_over_bare_img_tag() {
        let mut c = Fake { html: s("<img src=\"x.png\">"), image: true, ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Image(i) if i.bytes == pixel().bytes));
    }

    #[test]
    fn html_without_text_or_image_is_still_saved() {
        let mut c = Fake { html: s("<img src=\"x.png\">"), ..Fake::default() };
        assert!(matches!(Saved::read(&mut c), Saved::Html { html, plain: None } if html == "<img src=\"x.png\">"));
    }

    #[test]
    fn unknown_or_empty_clipboard_is_unreadable_and_not_restored() {
        let mut c = Fake::default();
        let saved = Saved::read(&mut c);
        assert!(matches!(saved, Saved::Unreadable));
        assert!(!saved.restorable());
        assert!(Saved::Text(String::new()).restorable());
    }
}
