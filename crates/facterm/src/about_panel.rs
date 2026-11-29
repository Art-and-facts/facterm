//! The native About panel on macOS (facterm → About facterm): the standard
//! panel with the icon, the version and credits with the GitHub link.

#[cfg(any(target_os = "macos", test))]
pub const GITHUB_URL: &str = "https://github.com/Art-and-facts";

/// The credits text and the GitHub link's range, in UTF-16 units.
#[cfg(any(target_os = "macos", test))]
pub fn credits() -> (String, std::ops::Range<usize>) {
    let text = format!("GitHub {GITHUB_URL}\nMade with ♥");
    let start = "GitHub ".encode_utf16().count();
    (text, start..start + GITHUB_URL.encode_utf16().count())
}

/// The heart's range in `text`, in UTF-16 units.
#[cfg(any(target_os = "macos", test))]
pub fn credits_heart(text: &str) -> std::ops::Range<usize> {
    let units = text.encode_utf16().count();
    units - 1..units
}

/// Points facterm → About facterm at `mac::show` instead of the bare standard
/// panel. Call once on the main thread, after the app has launched.
#[cfg(target_os = "macos")]
pub fn install() {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(menu) = app.mainMenu() else {
        return;
    };
    let standard = sel!(orderFrontStandardAboutPanel:);
    for top in menu.itemArray().iter() {
        let Some(sub) = top.submenu() else { continue };
        for item in sub.itemArray().iter() {
            if item.action() == Some(standard) {
                let target = mac::AboutTarget::new(mtm);
                unsafe {
                    item.setTarget(Some(&target));
                    item.setAction(Some(sel!(showFactermAbout:)));
                }
                // The menu item holds its target weakly; keep it for the app's life.
                std::mem::forget(target);
                return;
            }
        }
    }
}

/// Presses facterm → About facterm, as a click would (smoke tests).
#[cfg(target_os = "macos")]
pub fn press_menu_item() {
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return;
    };
    for top in menu.itemArray().iter() {
        let Some(sub) = top.submenu() else { continue };
        for (i, item) in sub.itemArray().iter().enumerate() {
            if item.action() == Some(sel!(showFactermAbout:)) {
                sub.performActionForItemAtIndex(i as isize);
                return;
            }
        }
    }
    eprintln!("smoke: the About menu item was not found");
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationIcon, NSAboutPanelOptionApplicationName,
        NSAboutPanelOptionApplicationVersion, NSAboutPanelOptionCredits, NSAboutPanelOptionVersion,
        NSApplication, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
        NSImage, NSLinkAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
        NSTextAlignment,
    };
    use objc2_foundation::{
        NSData, NSDictionary, NSMutableAttributedString, NSRange, NSString, NSURL,
    };

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "FactermAboutTarget"]
        pub struct AboutTarget;

        impl AboutTarget {
            #[unsafe(method(showFactermAbout:))]
            fn show_facterm_about(&self, _sender: Option<&AnyObject>) {
                show(self.mtm());
            }
        }
    );

    impl AboutTarget {
        pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
            unsafe { msg_send![Self::alloc(mtm), init] }
        }
    }

    fn range(r: std::ops::Range<usize>) -> NSRange {
        NSRange::new(r.start, r.end - r.start)
    }

    fn show(mtm: MainThreadMarker) {
        let (text, link) = super::credits();
        let heart = super::credits_heart(&text);
        let all = range(0..text.encode_utf16().count());
        unsafe {
            let credits = NSMutableAttributedString::initWithString(
                NSMutableAttributedString::alloc(),
                &NSString::from_str(&text),
            );
            let style = NSMutableParagraphStyle::new();
            style.setAlignment(NSTextAlignment::Center);
            credits.addAttribute_value_range(NSParagraphStyleAttributeName, &style, all);
            credits.addAttribute_value_range(
                NSFontAttributeName,
                &NSFont::systemFontOfSize(11.0),
                all,
            );
            credits.addAttribute_value_range(
                NSForegroundColorAttributeName,
                &NSColor::labelColor(),
                all,
            );
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(super::GITHUB_URL)) {
                credits.addAttribute_value_range(NSLinkAttributeName, &url, range(link));
            }
            credits.addAttribute_value_range(
                NSForegroundColorAttributeName,
                &NSColor::systemRedColor(),
                range(heart),
            );
            let png = crate::icon::PNG;
            let icon = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png));
            let version = NSString::from_str(env!("CARGO_PKG_VERSION"));
            let name = NSString::from_str("facterm");
            let empty = NSString::from_str("");
            let mut keys = vec![
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionVersion,
                NSAboutPanelOptionCredits,
            ];
            let mut values: Vec<&AnyObject> = vec![&name, &version, &empty, &credits];
            if let Some(icon) = &icon {
                keys.push(NSAboutPanelOptionApplicationIcon);
                values.push(icon);
            }
            let options = NSDictionary::from_slices(&keys, &values);
            let app = NSApplication::sharedApplication(mtm);
            app.orderFrontStandardAboutPanelWithOptions(&options);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_text_and_link_range() {
        let (text, link) = credits();
        assert_eq!(text, "GitHub https://github.com/Art-and-facts\nMade with ♥");
        // The range is in UTF-16 units, as NSRange counts them.
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&units[link.start..link.end]).unwrap(),
            GITHUB_URL
        );
        let heart = credits_heart(&text);
        assert_eq!(String::from_utf16(&units[heart.clone()]).unwrap(), "♥");
    }
}
