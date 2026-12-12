//! What the app carries besides its code: the icons it draws and its mark.
//! Fonts are loaded in `theme`.

use std::borrow::Cow;

use gpui_kit::assets::icon_assets;
use gpui_kit::{AssetSource, Result, SharedString};

pub use gpui_kit::assets::IconName;

// The icons of our own views. The component library's controls bring
// theirs (`gpui_kit::assets::Assets`). An icon that is drawn but not listed
// here shows as nothing: add it.
icon_assets!(
    Icons,
    [
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        AudioLines,
        Brain,
        Calendar,
        CalendarClock,
        CalendarDays,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        ChevronsDownUp,
        CircleCheck,
        CircleX,
        Cloud,
        CloudDownload,
        Copy,
        CornerDownLeft,
        Download,
        Ellipsis,
        ExternalLink,
        Eye,
        File,
        FilePlus,
        FileDiff,
        FileText,
        Film,
        Folder,
        FolderOpen,
        FolderPlus,
        Hash,
        House,
        Image,
        Info,
        Lightbulb,
        Link,
        KeyRound,
        List,
        ListChecks,
        LoaderCircle,
        Maximize2,
        Network,
        OctagonAlert,
        Pause,
        Pin,
        PinOff,
        PanelLeft,
        PanelRight,
        Paperclip,
        PenLine,
        Play,
        Plus,
        Puzzle,
        Quote,
        RefreshCw,
        RotateCcw,
        Search,
        Settings,
        SquareCheck,
        SquarePen,
        Tag,
        Trash,
        TriangleAlert,
        Upload,
        Type,
        Volume2,
        VolumeX,
        X,
        ZoomIn,
        ZoomOut,
    ]
);

/// The Otake mark: two mirrored folds. Drawn in the text color.
pub const MARK: &[u8] = include_bytes!("../assets/brand/otake-mark.svg");

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Icons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            // The library's source answers an unknown path with an error.
            None => Ok(gpui_kit::assets::Assets.load(path).unwrap_or(None)),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Icons.list(path)?;
        paths.extend(gpui_kit::assets::Assets.list(path).unwrap_or_default());
        Ok(paths)
    }
}
