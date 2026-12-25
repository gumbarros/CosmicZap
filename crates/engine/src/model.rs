//! Shared data for accounts, conversations and media.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// Chat JID string: `<phone>@s.whatsapp.net`, `<id>@g.us`, or `<id>@lid`.
pub type ChatId = String;

/// Live activity another participant is performing in a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatActivity {
    Typing,
    RecordingAudio,
}

/// Stable folder name for a linked WhatsApp account on this computer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountId(pub String);

impl AccountId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn first() -> Self {
        Self("1".into())
    }

    /// Folder name allocated by the roster: one or more digits, no leading
    /// zero, so it cannot be an absolute path or climb out of `accounts/`.
    pub fn is_safe(value: &str) -> bool {
        let mut chars = value.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        first.is_ascii_digit() && first != '0' && chars.all(|character| character.is_ascii_digit())
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::is_safe(value).then(|| Self(value.to_owned()))
    }
}

impl std::fmt::Display for AccountId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for AccountId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// A composer quote, optionally from a different chat (a private group reply).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyTarget {
    pub id: String,
    pub chat: Option<ChatId>,
}

impl ReplyTarget {
    /// Returns the explicit group source, or the destination for an ordinary same-chat reply.
    pub fn source_chat<'a>(&'a self, destination: &'a str) -> &'a str {
        self.chat.as_deref().unwrap_or(destination)
    }
}

impl From<String> for ReplyTarget {
    /// Wraps a same-chat message id without inventing a cross-chat source.
    fn from(id: String) -> Self {
        Self { id, chat: None }
    }
}

impl From<&str> for ReplyTarget {
    /// Wraps a same-chat message id without inventing a cross-chat source.
    fn from(id: &str) -> Self {
        id.to_owned().into()
    }
}

impl std::ops::Deref for ReplyTarget {
    type Target = str;

    /// Exposes the message id for existing transcript lookup helpers.
    fn deref(&self) -> &str {
        &self.id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatKind {
    Direct,
    Group,
    /// Read-only newsletter or broadcast list.
    Broadcast,
}

impl ChatKind {
    pub fn from_id(id: &str) -> Self {
        match id.rsplit('@').next() {
            Some("g.us") => Self::Group,
            Some("newsletter") | Some("broadcast") => Self::Broadcast,
            _ => Self::Direct,
        }
    }
}

/// A local chat label: a name, a colour, and nothing that leaves this computer.
/// Not a WhatsApp Business label; CosmicZap neither reads nor syncs those.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    pub name: String,
    /// `#rrggbb`, lower case.
    pub color_hex: String,
    pub created_at: i64,
}

/// A subgroup linked to a WhatsApp Community.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunitySubgroup {
    pub id: ChatId,
    pub name: String,
    pub participant_count: Option<u32>,
    /// Whether this is the community's default Announcements group.
    pub is_default_sub_group: bool,
    /// Whether this is the community's General chat subgroup.
    pub is_general_chat: bool,
    /// Whether this subgroup is hidden from non-members.
    pub is_hidden_group: bool,
}

/// A WhatsApp Community parent group and its linked subgroups.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunityInfo {
    pub id: ChatId,
    pub name: String,
    pub description: Option<String>,
    pub participant_count: Option<u32>,
    pub subgroups: Vec<CommunitySubgroup>,
}

impl CommunityInfo {
    /// Returns the community's default Announcements subgroup, when present.
    pub fn announcements(&self) -> Option<&CommunitySubgroup> {
        self.subgroups.iter().find(|sg| sg.is_default_sub_group)
    }
}

/// Maximum size of an attachment downloaded without the reader asking.
pub const ATTACHMENT_DOWNLOAD_LIMIT: u64 = 64 * 1024 * 1024;

/// Attachment metadata, download state, and optional local file. Download keys
/// remain in the archive's raw message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub mime: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Parent message id when WhatsApp sent this picture or video as an album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// Decrypted downloaded file.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// Non-persisted download state.
    #[serde(skip)]
    pub state: MediaState,
}

impl Media {
    /// Whether the attachment's declared size may download automatically.
    ///
    /// A missing size is represented as zero and is allowed here. The worker
    /// still enforces the limit while streaming an automatic download.
    pub fn is_within_download_limit(&self) -> bool {
        self.size <= ATTACHMENT_DOWNLOAD_LIMIT
    }
}

/// A second file a message plays on request: a motion photo's clip or an
/// audio sticker's sound. Its download keys stay in the archive.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    /// Decrypted downloaded file.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// Non-persisted download state.
    #[serde(skip)]
    pub state: MediaState,
}

/// Counts and sizes of the files in an account's media cache, for the
/// storage rows in Settings. The kind comes from each file's extension.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageStats {
    pub images: u64,
    pub image_bytes: u64,
    pub videos: u64,
    pub video_bytes: u64,
    pub stickers: u64,
    pub sticker_bytes: u64,
    pub other: u64,
    pub other_bytes: u64,
}

impl StorageStats {
    /// Counts one cached file of `bytes` under the kind its name says.
    /// Animated GIFs arrive as MP4 videos, so they count with the videos.
    pub fn add(&mut self, path: &std::path::Path, bytes: u64) {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let (count, total) = match extension.as_str() {
            "jpg" | "jpeg" | "png" | "heic" | "heif" | "bmp" | "tif" | "tiff" => {
                (&mut self.images, &mut self.image_bytes)
            }
            "mp4" | "m4v" | "mov" | "3gp" | "3gpp" | "webm" | "mkv" | "gif" => {
                (&mut self.videos, &mut self.video_bytes)
            }
            "webp" => (&mut self.stickers, &mut self.sticker_bytes),
            _ => (&mut self.other, &mut self.other_bytes),
        };
        *count += 1;
        *total = total.saturating_add(bytes);
    }

    /// Every cached byte counted.
    pub fn bytes_total(self) -> u64 {
        self.image_bytes
            .saturating_add(self.video_bytes)
            .saturating_add(self.sticker_bytes)
            .saturating_add(self.other_bytes)
    }

    /// Every cached file counted.
    pub fn files_total(self) -> u64 {
        self.images + self.videos + self.stickers + self.other
    }

    /// Filled width for `bytes` out of `total` on a track of `track` pixels.
    /// Empty when there is nothing to measure, so an empty cache draws no
    /// bar instead of dividing by zero.
    pub fn bar_width(bytes: u64, total: u64, track: f32) -> f32 {
        if total == 0 || track <= 0.0 {
            0.0
        } else {
            track * (bytes as f32 / total as f32)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum MediaState {
    #[default]
    Idle,
    Downloading,
    Failed(String),
}

/// The one ordering point between the reader's cancel and the worker's send.
///
/// The window cancels here directly rather than through a command, which
/// would wait in the same queue as the message it is meant to stop. Exactly
/// one side wins: a cancel means the message is never sent, and a commitment
/// means it is, so the strip never leaves ahead of a message that still goes.
#[derive(Clone, Debug, Default)]
pub struct UploadGate(std::sync::Arc<std::sync::atomic::AtomicU8>);

impl UploadGate {
    const OPEN: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTED: u8 = 2;

    fn settle(&self, outcome: u8) -> bool {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        self.0
            .compare_exchange(Self::OPEN, outcome, AcqRel, Acquire)
            .is_ok()
    }

    /// Cancels the send, unless it was already committed. Returns whether it
    /// is cancelled.
    pub fn cancel(&self) -> bool {
        self.settle(Self::CANCELLED) || self.is_cancelled()
    }

    /// Commits to the send, unless it was already cancelled. Returns whether
    /// it may go out.
    pub fn commit(&self) -> bool {
        self.settle(Self::COMMITTED) || !self.is_cancelled()
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire) == Self::CANCELLED
    }
}

/// A file going out, for the strip above its chat's composer. An empty name
/// is a pasted picture.
#[derive(Clone, Debug)]
pub struct Upload {
    pub id: u64,
    pub gate: UploadGate,
    pub chat: ChatId,
    pub name: String,
    pub percent: u8,
    /// Roughly how long the rest takes, once the pace is known.
    pub seconds_left: Option<u32>,
}

/// Decoded straight-alpha RGBA image bytes ready for the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

/// Contact names from app-state sync and message push names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contact {
    pub id: String,
    pub full_name: Option<String>,
    /// The first name saved with `full_name`, which WhatsApp shows where
    /// space is short, as in a group's member line. It may hold several
    /// words; only a contact saved with a separate first name has one.
    pub first_name: Option<String>,
    pub push_name: Option<String>,
    /// Whether the phone's address book has this person saved. A chat's
    /// name or a push name alone does not make a saved contact, so a
    /// status audience built from saved contacts reads this.
    pub saved: bool,
}

impl Contact {
    pub fn display_name(&self) -> Option<&str> {
        self.full_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .or(self.push_name.as_deref().filter(|name| !name.is_empty()))
    }

    /// The saved first name, when the address-book entry has one.
    pub fn first_name(&self) -> Option<&str> {
        self.full_name.as_deref().filter(|name| !name.is_empty())?;
        self.first_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// WhatsApp display name: address-book name or `~`-prefixed push name.
    pub fn label(&self) -> Option<String> {
        if let Some(name) = self.full_name.as_deref().filter(|name| !name.is_empty()) {
            return Some(name.to_owned());
        }
        self.push_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| format!("~{name}"))
    }
}

/// What names a staged attachment. It is handed out when the attachment is
/// staged and never changes afterwards, so work that finishes later can say
/// which attachment it belongs to instead of which place in the strip it sat
/// in when the work started.
pub type AttachmentId = u64;

/// A square region of a picture, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickerCrop {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

impl StickerCrop {
    /// The largest square in the middle of the picture.
    pub fn centered(width: u32, height: u32) -> Self {
        let side = width.min(height).max(1);
        Self {
            x: width.saturating_sub(side) / 2,
            y: height.saturating_sub(side) / 2,
            side,
        }
    }

    /// The same square kept inside a picture of this size.
    pub fn clamped(self, width: u32, height: u32) -> Self {
        let side = self.side.clamp(1, width.min(height).max(1));
        Self {
            x: self.x.min(width.saturating_sub(side)),
            y: self.y.min(height.saturating_sub(side)),
            side,
        }
    }

    /// The square moved by whole pixels, staying inside the picture.
    pub fn moved(self, dx: i64, dy: i64, width: u32, height: u32) -> Self {
        let shift = |at: u32, by: i64| (i64::from(at) + by).max(0) as u32;
        Self {
            x: shift(self.x, dx),
            y: shift(self.y, dy),
            ..self
        }
        .clamped(width, height)
    }

    /// The square resized around its center, staying inside the picture.
    pub fn resized(self, side: u32, width: u32, height: u32) -> Self {
        let center = |at: u32| i64::from(at) + i64::from(self.side) / 2;
        let half = i64::from(side) / 2;
        Self {
            x: (center(self.x) - half).max(0) as u32,
            y: (center(self.y) - half).max(0) as u32,
            side,
        }
        .clamped(width, height)
    }
}

/// Which part of a crop is being dragged. The edges move one side, a corner
/// moves two, and `Inside` moves the whole region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropEdge {
    Inside,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl CropEdge {
    /// Whether this part drags the region's left side.
    fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    /// Whether this part drags the region's right side.
    fn moves_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }

    /// Whether this part drags the region's top side.
    fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }

    /// Whether this part drags the region's bottom side.
    fn moves_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

/// The smallest crop side, so a drag cannot close the region to nothing.
pub const CROP_MIN_SIDE: u32 = 16;

/// A region of a picture to keep, in its pixels, as the picture is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PictureCrop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PictureCrop {
    /// The whole picture.
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width: width.max(1),
            height: height.max(1),
        }
    }

    /// The same region kept inside a picture of this size.
    pub fn clamped(self, width: u32, height: u32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let crop_width = self.width.clamp(1, width);
        let crop_height = self.height.clamp(1, height);
        Self {
            x: self.x.min(width - crop_width),
            y: self.y.min(height - crop_height),
            width: crop_width,
            height: crop_height,
        }
    }

    /// The region after one edge or corner is dragged by whole pixels.
    pub fn drag(self, edge: CropEdge, dx: i64, dy: i64, width: u32, height: u32) -> Self {
        let (width, height) = (i64::from(width.max(1)), i64::from(height.max(1)));
        let (mut left, mut top) = (i64::from(self.x), i64::from(self.y));
        let (mut right, mut bottom) = (left + i64::from(self.width), top + i64::from(self.height));
        if edge == CropEdge::Inside {
            return self.moved(dx, dy, width as u32, height as u32);
        }
        if edge.moves_left() {
            left += dx;
        }
        if edge.moves_right() {
            right += dx;
        }
        if edge.moves_top() {
            top += dy;
        }
        if edge.moves_bottom() {
            bottom += dy;
        }
        left = left.clamp(0, width);
        right = right.clamp(0, width);
        top = top.clamp(0, height);
        bottom = bottom.clamp(0, height);
        // A moving edge gives way to the fixed one, so the region keeps a
        // usable size without the picture's own edge being pushed out.
        let least = i64::from(CROP_MIN_SIDE).min(width).min(height);
        if edge.moves_left() {
            left = left.min(right - least).max(0);
        }
        if edge.moves_right() {
            right = right.max(left + least).min(width);
        }
        if edge.moves_top() {
            top = top.min(bottom - least).max(0);
        }
        if edge.moves_bottom() {
            bottom = bottom.max(top + least).min(height);
        }
        Self {
            x: left as u32,
            y: top as u32,
            width: (right - left).max(1) as u32,
            height: (bottom - top).max(1) as u32,
        }
    }

    /// The region moved by whole pixels, staying inside the picture.
    pub fn moved(self, dx: i64, dy: i64, width: u32, height: u32) -> Self {
        let shift = |at: u32, by: i64| (i64::from(at) + by).max(0) as u32;
        Self {
            x: shift(self.x, dx),
            y: shift(self.y, dy),
            ..self
        }
        .clamped(width, height)
    }

    /// The same content after the picture is turned a quarter clockwise. The
    /// picture's former height becomes its width.
    pub fn turned_clockwise(self, old_height: u32) -> Self {
        Self {
            x: old_height.saturating_sub(self.y + self.height),
            y: self.x,
            width: self.height,
            height: self.width,
        }
    }

    /// The same content after the picture is turned a quarter anticlockwise.
    pub fn turned_counter_clockwise(self, old_width: u32) -> Self {
        Self {
            x: self.y,
            y: old_width.saturating_sub(self.x + self.width),
            width: self.height,
            height: self.width,
        }
    }
}

/// Where a picture being edited comes from: a staged file, or a picture that
/// was pasted and only lives in memory.
#[derive(Clone, Debug, PartialEq)]
pub enum PictureSource {
    File(PathBuf),
    /// Straight RGBA rows, as the clipboard gives them.
    Pasted(Arc<Vec<u8>>),
}

/// What reading a staged file for the editor finds.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectedPicture {
    pub width: u32,
    pub height: u32,
    pub file: PictureFile,
}

/// A staged file's bytes as the editor opened on them. The preview, the block
/// colours and the written edit all come from these, so another picture saved
/// under the same name meanwhile is never drawn on in its place.
#[derive(Clone, Debug)]
pub struct PictureFile {
    pub hash: String,
    pub bytes: Arc<[u8]>,
}

impl PartialEq for PictureFile {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}

/// A staged picture on its way to being cropped and sent.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureEdit {
    /// The staged attachment it replaces, named rather than numbered, so that
    /// removing another attachment cannot point it at a different picture.
    pub target: AttachmentId,
    pub source: PictureSource,
    /// The source file as the editor opened on it. A pasted picture has none.
    pub file: Option<PictureFile>,
    /// The source picture's own size, before any turn.
    pub width: u32,
    pub height: u32,
    pub crop: PictureCrop,
    /// Quarter turns clockwise already applied to the source.
    pub turns: u8,
    /// What has been drawn on the picture, oldest first.
    pub marks: Vec<Mark>,
    /// Marks taken back by Undo, the latest last, for Redo to put back.
    pub undone: Vec<Mark>,
    /// The mark the pointer is drawing now, until it lets go.
    pub drawing: Option<Mark>,
    /// The colours a pixelated region is painted in.
    pub blocks: BlockColours,
}

impl PictureEdit {
    /// A whole, unturned picture from a staged attachment.
    pub fn new(target: AttachmentId, source: PictureSource, width: u32, height: u32) -> Self {
        Self {
            target,
            source,
            file: None,
            width: width.max(1),
            height: height.max(1),
            crop: PictureCrop::full(width, height),
            turns: 0,
            marks: Vec::new(),
            undone: Vec::new(),
            drawing: None,
            blocks: BlockColours::Unread,
        }
    }

    /// The editor on a staged file, as it was just read.
    pub fn of_file(target: AttachmentId, path: PathBuf, read: InspectedPicture) -> Self {
        Self {
            file: Some(read.file),
            ..Self::new(target, PictureSource::File(path), read.width, read.height)
        }
    }

    /// The editor reopened on a picture edited before, with its crop, turn
    /// and marks as they were left.
    pub fn reopened(target: AttachmentId, origin: PictureOrigin) -> Self {
        Self {
            crop: origin.crop,
            turns: origin.turns,
            marks: origin.marks,
            file: origin.file,
            ..Self::new(target, origin.source, origin.width, origin.height)
        }
    }

    /// What applying the edit writes, and what reopening it starts from.
    pub fn origin(&self) -> PictureOrigin {
        PictureOrigin {
            source: self.source.clone(),
            file: self.file.clone(),
            width: self.width,
            height: self.height,
            crop: self.crop,
            turns: self.turns,
            marks: self.marks.clone(),
        }
    }

    /// Starts a mark at `at`, in the source's own pixels. The crop tool
    /// draws nothing. Pixelating asks again for block colours that could not
    /// be read.
    pub fn begin_mark(&mut self, brush: Brush, at: Point) {
        if brush.tool == PictureTool::Pixelate && self.blocks == BlockColours::Failed {
            self.blocks = BlockColours::Unread;
        }
        self.drawing = Mark::start(brush, self.inside(at), self.width, self.height);
    }

    /// Carries the mark being drawn to `at`. A pen only takes a point once
    /// it is at least `step` pixels from the last one.
    pub fn extend_mark(&mut self, at: Point, step: f32) {
        let at = self.inside(at);
        if let Some(mark) = &mut self.drawing {
            mark.extend(at, step);
        }
    }

    /// Keeps the mark being drawn, unless it came to nothing. A new mark
    /// leaves nothing for Redo.
    pub fn finish_mark(&mut self) {
        if let Some(mark) = self.drawing.take()
            && mark.visible(self.width, self.height)
        {
            self.marks.push(mark);
            self.undone.clear();
        }
    }

    /// Picks another tool for the brush. The mark being drawn is kept as it
    /// stands, since only the tool that began it sees the pointer let go.
    pub fn pick_tool(&mut self, brush: &mut Brush, tool: PictureTool) {
        if brush.tool != tool {
            self.finish_mark();
            brush.tool = tool;
        }
    }

    pub fn undo(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.undone.push(mark);
        }
    }

    pub fn redo(&mut self) {
        if let Some(mark) = self.undone.pop() {
            self.marks.push(mark);
        }
    }

    /// Whether the block colours are still to be asked for: only pixelating
    /// needs them, and reading them decodes the whole picture.
    pub fn wants_blocks(&self, tool: PictureTool) -> bool {
        self.blocks == BlockColours::Unread
            && (tool == PictureTool::Pixelate
                || self
                    .marks
                    .iter()
                    .any(|mark| matches!(mark, Mark::Pixelate { .. })))
    }

    /// A point held inside the source picture.
    fn inside(&self, [x, y]: Point) -> Point {
        [
            x.clamp(0.0, self.width as f32),
            y.clamp(0.0, self.height as f32),
        ]
    }

    /// The source turned to the side the crop is measured in.
    pub fn displayed_size(&self) -> (u32, u32) {
        if self.turns.is_multiple_of(2) {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        }
    }

    /// Turns the picture, carrying the selection round with it.
    pub fn turned(self, clockwise: bool) -> Self {
        let (width, height) = self.displayed_size();
        let crop = if clockwise {
            self.crop.turned_clockwise(height)
        } else {
            self.crop.turned_counter_clockwise(width)
        };
        Self {
            turns: if clockwise {
                (self.turns + 1) % 4
            } else {
                (self.turns + 3) % 4
            },
            crop,
            ..self
        }
    }

    /// The whole picture again, the way it started: no turn and nothing
    /// cropped away. This is what the editor's Reset does, so it has to undo
    /// the turn as well as the region.
    pub fn reset(self) -> Self {
        Self {
            crop: PictureCrop::full(self.width, self.height),
            turns: 0,
            marks: Vec::new(),
            undone: Vec::new(),
            drawing: None,
            ..self
        }
    }
}

/// Where a staged picture came from before it was cropped. Keeping it means
/// cropping the same picture again opens on the original with its crop, so a
/// second pass does not stack another lossy generation on the first.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureOrigin {
    pub source: PictureSource,
    pub file: Option<PictureFile>,
    pub width: u32,
    pub height: u32,
    pub crop: PictureCrop,
    pub turns: u8,
    /// Kept apart from the pixels, so reopening the picture can still take
    /// them back.
    pub marks: Vec<Mark>,
}

/// A point on a picture being edited, in the source's own pixels before any
/// turn, so turning or cropping afterwards leaves a mark where it was drawn.
pub type Point = [f32; 2];

/// What a drag on the picture does in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureTool {
    Crop,
    Pen,
    Highlighter,
    Arrow,
    Rectangle,
    Pixelate,
}

impl PictureTool {
    /// Every tool, in the order the editor offers them.
    pub const ALL: [Self; 6] = [
        Self::Crop,
        Self::Pen,
        Self::Highlighter,
        Self::Arrow,
        Self::Rectangle,
        Self::Pixelate,
    ];

    /// Whether the tool draws in an ink and a thickness.
    pub fn inked(self) -> bool {
        !matches!(self, Self::Crop | Self::Pixelate)
    }
}

/// The editor's fixed choice of colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
    White,
    Black,
}

impl Ink {
    pub const ALL: [Self; 7] = [
        Self::Red,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::White,
        Self::Black,
    ];

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Red => [235, 64, 52],
            Self::Yellow => [250, 204, 21],
            Self::Green => [34, 197, 94],
            Self::Blue => [59, 130, 246],
            Self::Purple => [168, 85, 247],
            Self::White => [255, 255, 255],
            Self::Black => [17, 17, 17],
        }
    }
}

/// A line's weight, measured against the picture's longer side so a mark
/// looks the same on a small screenshot as on a large photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thickness {
    Thin,
    Medium,
    Thick,
}

impl Thickness {
    /// The line's width in the pixels of a picture this big.
    pub fn pixels(self, width: u32, height: u32) -> f32 {
        let share = match self {
            Self::Thin => 0.004,
            Self::Medium => 0.008,
            Self::Thick => 0.016,
        };
        (width.max(height) as f32 * share).max(2.0)
    }
}

/// How many times wider a highlighter is than a pen of the same thickness.
pub const HIGHLIGHTER_SPREAD: f32 = 3.0;
/// The highlighter's opacity, so what is under it still reads.
pub const HIGHLIGHTER_ALPHA: u8 = 102;

/// The editor's drawing choices. The app keeps them for the session, never
/// in settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brush {
    pub tool: PictureTool,
    pub ink: Ink,
    pub thickness: Thickness,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            tool: PictureTool::Pen,
            ink: Ink::Red,
            thickness: Thickness::Medium,
        }
    }
}

/// Something drawn on a picture, in the source's own pixels before any turn.
/// Widths are in the same pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Pen {
        points: Vec<Point>,
        ink: Ink,
        width: f32,
    },
    Highlighter {
        points: Vec<Point>,
        ink: Ink,
        width: f32,
    },
    Arrow {
        from: Point,
        to: Point,
        ink: Ink,
        width: f32,
    },
    Rectangle {
        from: Point,
        to: Point,
        ink: Ink,
        width: f32,
    },
    /// Every block of `pixel_block`'s side the region touches is painted
    /// over with its average colour.
    Pixelate { from: Point, to: Point },
}

impl Mark {
    /// The corners of a region of a picture this big that holds all of the
    /// mark, its width included.
    pub fn bounds(&self, width: u32, height: u32) -> [Point; 2] {
        let around = |points: &[Point], room: f32| {
            points.iter().fold(
                [[f32::INFINITY; 2], [f32::NEG_INFINITY; 2]],
                |[low, high], [x, y]| {
                    [
                        [low[0].min(x - room), low[1].min(y - room)],
                        [high[0].max(x + room), high[1].max(y + room)],
                    ]
                },
            )
        };
        match self {
            Self::Pen { points, width, .. } | Self::Highlighter { points, width, .. } => {
                around(points, *width)
            }
            Self::Arrow {
                from, to, width, ..
            } => {
                let [one, other] = arrow_barbs(*from, *to, *width);
                around(&[*from, *to, one, other], *width)
            }
            Self::Rectangle {
                from, to, width, ..
            } => around(&[*from, *to], *width),
            Self::Pixelate { from, to } => around(&[*from, *to], pixel_block(width, height) as f32),
        }
    }

    /// The mark a drag starting at `at` begins, on a picture this big.
    fn start(brush: Brush, at: Point, width: u32, height: u32) -> Option<Self> {
        let ink = brush.ink;
        let line = brush.thickness.pixels(width, height);
        Some(match brush.tool {
            PictureTool::Crop => return None,
            PictureTool::Pen => Self::Pen {
                points: vec![at],
                ink,
                width: line,
            },
            PictureTool::Highlighter => Self::Highlighter {
                points: vec![at],
                ink,
                width: line * HIGHLIGHTER_SPREAD,
            },
            PictureTool::Arrow => Self::Arrow {
                from: at,
                to: at,
                ink,
                width: line,
            },
            PictureTool::Rectangle => Self::Rectangle {
                from: at,
                to: at,
                ink,
                width: line,
            },
            PictureTool::Pixelate => Self::Pixelate { from: at, to: at },
        })
    }

    fn extend(&mut self, at: Point, step: f32) {
        match self {
            Self::Pen { points, .. } | Self::Highlighter { points, .. } => {
                let far = points
                    .last()
                    .is_none_or(|last| (last[0] - at[0]).hypot(last[1] - at[1]) >= step);
                if far {
                    points.push(at);
                }
            }
            Self::Arrow { to, .. } | Self::Rectangle { to, .. } | Self::Pixelate { to, .. } => {
                *to = at;
            }
        }
    }

    /// Whether the mark leaves anything to see on a picture this big: a
    /// click with the pen leaves a dot, but a shape needs some size, and a
    /// pixelated region at least one block.
    fn visible(&self, width: u32, height: u32) -> bool {
        let sized = |from: &Point, to: &Point| (from[0] - to[0]).hypot(from[1] - to[1]) >= 1.0;
        match self {
            Self::Pen { .. } | Self::Highlighter { .. } => true,
            Self::Arrow { from, to, .. } | Self::Rectangle { from, to, .. } => sized(from, to),
            Self::Pixelate { from, to } => {
                sized(from, to) && !pixel_cells(*from, *to, width, height).is_empty()
            }
        }
    }

    /// The colour it is drawn in, straight RGBA, when it has one.
    pub fn rgba(&self) -> Option<[u8; 4]> {
        let ([r, g, b], alpha) = match self {
            Self::Pen { ink, .. } | Self::Arrow { ink, .. } | Self::Rectangle { ink, .. } => {
                (ink.rgb(), u8::MAX)
            }
            Self::Highlighter { ink, .. } => (ink.rgb(), HIGHLIGHTER_ALPHA),
            Self::Pixelate { .. } => return None,
        };
        Some([r, g, b, alpha])
    }
}

/// The ends of an arrow's two barbs, which both start at its point.
pub fn arrow_barbs(from: Point, to: Point, width: f32) -> [Point; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let length = dx.hypot(dy).max(f32::EPSILON);
    let head = (width * 4.0).min(length * 0.6);
    let (ux, uy) = (dx / length, dy / length);
    let (sin, cos) = std::f32::consts::FRAC_PI_6.sin_cos();
    [-1.0f32, 1.0].map(|side| {
        let (rx, ry) = (ux * cos - side * uy * sin, side * ux * sin + uy * cos);
        [to[0] - rx * head, to[1] - ry * head]
    })
}

/// How far the editor is with the colours of its pixelated regions, which are
/// read from the picture off the interface thread.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockColours {
    Unread,
    Reading,
    Read(std::sync::Arc<PictureBlocks>),
    Failed,
}

impl BlockColours {
    pub fn read(&self) -> Option<&PictureBlocks> {
        match self {
            Self::Read(blocks) => Some(blocks),
            Self::Unread | Self::Reading | Self::Failed => None,
        }
    }
}

/// Every pixelation block's average colour, on the grid `pixel_cells` lays
/// out. The written picture and the editor's preview both paint from it.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureBlocks {
    block: u32,
    columns: u32,
    colours: Vec<[u8; 4]>,
}

impl PictureBlocks {
    /// The blocks of a picture this big, each painted by `average` from the
    /// `[left, top, right, bottom]` region it covers.
    pub fn new(width: u32, height: u32, average: impl Fn([u32; 4]) -> [u8; 4]) -> Self {
        let block = pixel_block(width, height);
        let columns = width.div_ceil(block);
        let colours = (0..height.div_ceil(block))
            .flat_map(|row| {
                (0..columns).map(move |column| {
                    let (x, y) = (column * block, row * block);
                    [x, y, (x + block).min(width), (y + block).min(height)]
                })
            })
            .map(average)
            .collect();
        Self {
            block,
            columns,
            colours,
        }
    }

    /// The straight RGBA colour of a cell `pixel_cells` gave.
    pub fn colour(&self, [left, top, ..]: [u32; 4]) -> Option<[u8; 4]> {
        let at = (top / self.block) * self.columns + left / self.block;
        self.colours.get(at as usize).copied()
    }
}

/// The side of a pixelated block in a picture this big, in its pixels.
pub fn pixel_block(width: u32, height: u32) -> u32 {
    (width.max(height) / 60).max(8)
}

/// The blocks a pixelated region covers, as `[left, top, right, bottom]` in
/// the source's pixels: the region grown out to whole blocks of a grid that
/// starts at the picture's corner, and kept inside the picture.
pub fn pixel_cells(from: Point, to: Point, width: u32, height: u32) -> Vec<[u32; 4]> {
    let block = pixel_block(width, height);
    let span = |a: f32, b: f32, limit: u32| {
        let low = (a.min(b).max(0.0) as u32 / block) * block;
        let high = (a.max(b).max(0.0).ceil() as u32).min(limit);
        (low, high)
    };
    let (left, right) = span(from[0], to[0], width);
    let (top, bottom) = span(from[1], to[1], height);
    let mut cells = Vec::new();
    for y in (top..bottom).step_by(block as usize) {
        for x in (left..right).step_by(block as usize) {
            cells.push([x, y, (x + block).min(width), (y + block).min(height)]);
        }
    }
    cells
}

/// Where a point of the source is once the picture is turned `turns`
/// quarters clockwise. `width` and `height` are the source's own.
pub fn turned_point([x, y]: Point, turns: u8, width: u32, height: u32) -> Point {
    let (w, h) = (width as f32, height as f32);
    match turns % 4 {
        1 => [h - y, x],
        2 => [w - x, h - y],
        3 => [y, w - x],
        _ => [x, y],
    }
}

/// The source's point that a point of the turned picture shows.
pub fn unturned_point([x, y]: Point, turns: u8, width: u32, height: u32) -> Point {
    let (w, h) = (width as f32, height as f32);
    match turns % 4 {
        1 => [y, h - x],
        2 => [w - x, h - y],
        3 => [w - y, x],
        _ => [x, y],
    }
}

/// A picture on its way to becoming a sticker.
#[derive(Clone, Debug, PartialEq)]
pub struct StickerDraft {
    pub source: PathBuf,
    pub width: u32,
    pub height: u32,
    /// The picture has see-through pixels.
    pub transparent: bool,
    pub crop: StickerCrop,
    /// Keep see-through pixels instead of filling them with white.
    pub keep_transparent: bool,
    /// Emojis typed for search, WhatsApp's suggestions, or both.
    pub emojis: String,
}

/// Sticker pack stored as a folder of WebP files, imported or made here.
#[derive(Clone, Debug, PartialEq)]
pub struct StickerPack {
    pub name: String,
    pub dir: PathBuf,
    pub stickers: Vec<PathBuf>,
    /// Put together in CosmicZap, so stickers can be filed into it.
    pub local: bool,
}

/// Markup offered for selected composer text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerFormat {
    Bold,
    Italic,
    Strikethrough,
    Monospace,
}

impl ComposerFormat {
    pub fn marker(self) -> &'static str {
        match self {
            Self::Bold => "*",
            Self::Italic => "_",
            Self::Strikethrough => "~",
            Self::Monospace => "```",
        }
    }
}

/// GIF search failure.
#[derive(Clone, Debug, PartialEq)]
pub struct GifError {
    pub message: String,
    /// GIPHY rejected the API key.
    pub bad_key: bool,
}

/// One page from GIPHY, with an offset based on all returned API entries.
#[derive(Clone, Debug, PartialEq)]
pub struct GifPage {
    pub gifs: Vec<Gif>,
    pub next_offset: Option<usize>,
}

/// A GIF found through GIPHY.
#[derive(Clone, Debug, PartialEq)]
pub struct Gif {
    pub id: String,
    /// Downloaded still-frame path.
    pub still: Option<PathBuf>,
    /// Downloaded animated thumbnail shown while the tile is visible.
    pub animated: Option<PathBuf>,
    /// URL and file extension of the animated thumbnail, downloaded when the
    /// tile first shows.
    pub animated_source: Option<(String, String)>,
    pub mp4: String,
    pub width: u32,
    pub height: u32,
}

/// The backgrounds a text status can be posted on, as 0xAARRGGBB.
pub const BACKGROUNDS: [u32; 6] = [
    0xFF1E6E4F, 0xFF1F3A5F, 0xFF5B2A6E, 0xFF7A2E1D, 0xFF2E4A2E, 0xFF3A3A3A,
];

#[derive(Clone, Debug, PartialEq, Eq)]
/// A display-name mention selected in the composer and captured with a send.
pub struct ComposerMention {
    pub id: String,
    pub name: String,
}
