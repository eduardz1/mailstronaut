//! Icons: those of the Kit, and a few more for mail.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

gpui::assets::icon_assets!(
    MailIcons,
    [
        AlarmClock,
        AlarmClockCheck,
        Archive,
        AtSign,
        Ban,
        Bold,
        Calendar,
        CalendarPlus,
        CircleAlert,
        Download,
        Ellipsis,
        ExternalLink,
        FilePen,
        FileText,
        Folder,
        FolderInput,
        Forward,
        Image,
        Inbox,
        Italic,
        Keyboard,
        Languages,
        Link,
        List,
        ListChecks,
        ListFilter,
        ListOrdered,
        Mail,
        MailOpen,
        MapPin,
        Paperclip,
        RefreshCw,
        Repeat,
        Reply,
        ReplyAll,
        Send,
        Sparkles,
        SquarePen,
        User,
        Star,
        Strikethrough,
        SunMoon,
        Trash,
        Underline,
        Users
    ]
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = MailIcons.load(path)? {
            return Ok(Some(icon));
        }
        gpui::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut paths = gpui::assets::Assets.list(path)?;
        paths.extend(MailIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::assets::IconName;

    #[test]
    fn every_mail_action_icon_is_bundled_alongside_component_icons() {
        for icon in [
            IconName::SquarePen,
            IconName::RefreshCw,
            IconName::SunMoon,
            IconName::Send,
            IconName::Paperclip,
            IconName::Users,
            IconName::Trash,
            IconName::FileText,
            IconName::Settings,
        ] {
            let bytes = Assets
                .load(&icon.path())
                .expect("bundled asset")
                .expect("SVG");
            assert!(!bytes.is_empty());
        }
    }
}
