//! Icons (Lucide, through GPUI Kit) and the files the window loads: the logo and the
//! icons the components draw.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon as KitIcon;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// The icons TableMux draws, by what they mean.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Import,
    PanelLeft,
    PanelRight,
    PanelBottom,
    Table,
    View,
    Function,
    Sequence,
    Refresh,
    Plus,
    Minus,
    Database,
    Back,
    Search,
    Play,
    Stop,
    Filter,
    Export,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Close,
    Code,
    Sun,
    Moon,
    Check,
    Key,
    Link,
    More,
    ArrowRight,
    Activity,
    Copy,
    Trash,
    Pause,
    Folder,
    History,
    Warning,
}

impl Icon {
    pub fn name(self) -> IconName {
        use Icon::*;
        match self {
            Import => IconName::Import,
            PanelLeft => IconName::PanelLeft,
            PanelRight => IconName::PanelRight,
            PanelBottom => IconName::PanelBottom,
            Table => IconName::Table2,
            View => IconName::Eye,
            Function => IconName::SquareFunction,
            Sequence => IconName::Hash,
            Refresh => IconName::RefreshCw,
            Plus => IconName::Plus,
            Minus => IconName::Minus,
            Database => IconName::Database,
            Back => IconName::ChevronLeft,
            Search => IconName::Search,
            Play => IconName::Play,
            Stop => IconName::Square,
            Filter => IconName::ListFilter,
            Export => IconName::Share,
            ChevronLeft => IconName::ChevronLeft,
            ChevronRight => IconName::ChevronRight,
            ChevronDown => IconName::ChevronDown,
            Close => IconName::X,
            Code => IconName::CodeXml,
            Sun => IconName::Sun,
            Moon => IconName::Moon,
            Check => IconName::Check,
            Key => IconName::KeyRound,
            Link => IconName::Link,
            More => IconName::Ellipsis,
            ArrowRight => IconName::ArrowRight,
            Activity => IconName::Activity,
            Copy => IconName::Copy,
            Trash => IconName::Trash,
            Pause => IconName::Pause,
            Folder => IconName::Folder,
            History => IconName::Clock,
            Warning => IconName::TriangleAlert,
        }
    }

    pub fn kit(self) -> KitIcon {
        KitIcon::new(self.name())
    }
}

gpui_kit::assets::icon_assets!(AppIcons, [
    Import, PanelLeft, PanelRight, PanelBottom, Table2, Eye, SquareFunction, Hash, RefreshCw, Plus, Minus,
    Database, ChevronLeft, Search, Play, Square, ListFilter, Share, ChevronRight, ChevronDown, X, CodeXml,
    Sun, Moon, Check, KeyRound, Link, Ellipsis, ArrowRight, Activity, Copy, Trash, Pause, Folder, Clock,
    TriangleAlert,
]);

const MARK_SVG: &[u8] = include_bytes!("../../assets/tablemux-icon-transparent.svg");
pub const MARK: &str = "tablemux/mark.svg";

/// Everything the window loads: the logo, TableMux's icons, then the rest of Lucide.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == MARK {
            return Ok(Some(Cow::Borrowed(MARK_SVG)));
        }
        if let Some(v) = AppIcons.load(path)? {
            return Ok(Some(v));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut v = AppIcons.list(path)?;
        v.extend(gpui_kit::assets::AllAssets.list(path)?);
        Ok(v)
    }
}
