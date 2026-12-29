//! Prepares and uploads outgoing attachments.

use super::*;

/// Maximum attachment-preview dimension.
pub(super) const THUMBNAIL_SIDE: u32 = 96;

/// Uploaded attachment protobuf and archive content.
pub(in crate::backend) struct Prepared {
    pub(super) message: wa::Message,
    pub(super) content: Content,
    pub(super) thumbnail: Option<Vec<u8>>,
    pub(super) bytes: Vec<u8>,
    pub(super) mime: String,
    pub(super) file_name: Option<String>,
}

pub(super) fn encode_jpeg(image: &image::DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality);
    encoder
        .encode_image(&image.to_rgb8())
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

/// Builds the pre-download attachment thumbnail.
pub(super) fn thumbnail_jpeg(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let small = image.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE);
    encode_jpeg(&small, 60).ok()
}

/// A file being sent, shown above the composer from before it is prepared
/// until this drops, whether it went out or not.
pub(super) struct Uploading {
    pub(super) id: u64,
    pub(super) progress: Arc<std::sync::Mutex<Progress>>,
    /// Shared with the window's strip: a cancel stops the upload at its next
    /// read, and `Worker::outbound` settles it against the send.
    pub(super) gate: UploadGate,
}

impl Uploading {
    pub(super) fn new(
        events: std::sync::mpsc::Sender<Event>,
        waker: Waker,
        gate: UploadGate,
        chat: ChatId,
        name: String,
    ) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let shown = gate.clone();
        let mut progress = Progress::new(events, waker, move |percent, seconds_left| {
            Event::UploadProgress {
                id,
                gate: shown.clone(),
                chat: chat.clone(),
                name: name.clone(),
                percent,
                seconds_left,
            }
        });
        progress.report(0, 1);
        Self {
            id,
            progress: Arc::new(std::sync::Mutex::new(progress)),
            gate,
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        self.gate.is_cancelled()
    }
}

impl Drop for Uploading {
    fn drop(&mut self) {
        let progress = self
            .progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = progress.events.send(Event::UploadEnded { id: self.id });
        progress.waker.wake();
    }
}

/// Encrypted media for `upload_stream` whose reads report how much has gone
/// out.
pub(super) struct Counted {
    pub(super) data: Arc<Vec<u8>>,
    pub(super) progress: Arc<std::sync::Mutex<Progress>>,
    pub(super) gate: UploadGate,
}

impl whatsapp_rust::wacore::upload::UploadSource for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn reader_from(&self, offset: u64) -> io::Result<Box<dyn io::Read + Send>> {
        Ok(Box::new(CountedReader {
            data: Arc::clone(&self.data),
            position: usize::try_from(offset)
                .map_or(self.data.len(), |offset| offset.min(self.data.len())),
            progress: Arc::clone(&self.progress),
            gate: self.gate.clone(),
        }))
    }
}

pub(super) struct CountedReader {
    pub(super) data: Arc<Vec<u8>>,
    pub(super) position: usize,
    pub(super) progress: Arc<std::sync::Mutex<Progress>>,
    pub(super) gate: UploadGate,
}

impl io::Read for CountedReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.gate.is_cancelled() {
            return Err(io::Error::other(UPLOAD_CANCELLED));
        }
        let rest = &self.data[self.position..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        self.position += count;
        self.progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .report(self.position as u64, self.data.len() as u64);
        Ok(count)
    }
}

/// Why a cancelled upload stopped; it never reaches the reader.
pub(super) const UPLOAD_CANCELLED: &str = "Upload cancelled";

/// Uploads like `Client::upload`, telling `uploading` how much has gone out.
pub(super) async fn upload_media(
    client: &Client,
    bytes: Vec<u8>,
    media_type: MediaType,
    uploading: Option<&Uploading>,
) -> Result<whatsapp_rust::upload::UploadResponse, String> {
    let Some(uploading) = uploading else {
        return client
            .upload(bytes, media_type, UploadOptions::default())
            .await
            .map_err(|error| error.to_string());
    };
    if uploading.cancelled() {
        return Err(UPLOAD_CANCELLED.to_owned());
    }
    let file_length = bytes.len() as u64;
    let encrypted = tokio::task::spawn_blocking(move || {
        whatsapp_rust::wacore::upload::encrypt_media_with_key_and_sidecar(
            &bytes, media_type, None, None,
        )
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    let info = whatsapp_rust::wacore::upload::EncryptedMediaInfo {
        media_key: encrypted.media_key,
        file_sha256: encrypted.file_sha256,
        file_enc_sha256: encrypted.file_enc_sha256,
        file_length,
        streaming_sidecar: encrypted.streaming_sidecar,
    };
    let source = Counted {
        data: Arc::new(encrypted.data_to_upload),
        progress: Arc::clone(&uploading.progress),
        gate: uploading.gate.clone(),
    };
    client
        .upload_stream(source, info, media_type)
        .await
        .map_err(|error| error.to_string())
}

/// Uploads a recording and builds a push-to-talk message with waveform.
pub(super) async fn prepare_voice(
    client: &Client,
    bytes: Vec<u8>,
    seconds: u32,
    waveform: Vec<u8>,
    context: Option<Box<wa::ContextInfo>>,
) -> Result<Prepared, String> {
    let mime = "audio/ogg; codecs=opus".to_owned();
    let size = bytes.len() as u64;
    let upload = client
        .upload(bytes.clone(), MediaType::Audio, UploadOptions::default())
        .await
        .map_err(|error| error.to_string())?;
    let message = audio_message(upload, {
        let mut options = AudioOptions::default()
            .with_mimetype(mime.clone())
            .with_duration_seconds(seconds)
            .with_ptt(true)
            .with_waveform(waveform.clone().into());
        options.context_info = context;
        options
    });
    Ok(Prepared {
        message,
        content: Content::Audio {
            media: media(Some(&mime), Some(size), None, None),
            seconds: Some(seconds),
            voice_note: true,
            waveform,
        },
        thumbnail: None,
        bytes,
        mime,
        file_name: None,
    })
}

/// The mimetype an attached audio file is sent under as an audio message,
/// or `None` when phones cannot play it inline (WAV, FLAC, AIFF, WMA and the
/// like), so it goes as a document and arrives as the original file (#162).
/// WhatsApp's audio messages are MP3, AAC, M4A, AMR and OGG.
pub(super) fn whatsapp_audio_mime(mime: &str) -> Option<&'static str> {
    match mime {
        "audio/mpeg" | "audio/mp3" => Some("audio/mpeg"),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => Some("audio/mp4"),
        "audio/aac" => Some("audio/aac"),
        "audio/amr" => Some("audio/amr"),
        "audio/ogg" => Some("audio/ogg"),
        _ => None,
    }
}

/// Whether an attached video goes as a video message. Phones play only MP4
/// inline, and WhatsApp drops a video message in another container (a
/// QuickTime `.mov`, WebM, MKV, AVI) without telling either side, so the
/// recipient gets nothing (#553). Those go as documents and arrive as the
/// original file; CosmicZap does not transcode.
pub(super) fn whatsapp_video_mime(mime: &str) -> bool {
    mime == "video/mp4"
}

/// A photo as it is sent, with a separate small JPEG preview.
pub(super) struct InlinePhoto {
    pub(super) bytes: Vec<u8>,
    pub(super) mime: &'static str,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) thumbnail: Option<Vec<u8>>,
}

impl InlinePhoto {
    /// A JPEG goes as it is. Anything else is encoded afresh from its pixels,
    /// so nothing else its file holds is sent, whatever its name says it is.
    pub(super) fn from_file(bytes: Vec<u8>) -> Result<Self, String> {
        let format = image::guess_format(&bytes).map_err(|error| error.to_string())?;
        let picture = image::load_from_memory_with_format(&bytes, format)
            .map_err(|error| error.to_string())?;
        if format == image::ImageFormat::Jpeg {
            return Ok(Self::with_body(&picture, bytes, "image/jpeg"));
        }
        Self::from_pixels(&picture)
    }

    /// Encodes a picture with any see-through pixel as a PNG, which keeps its
    /// background clear (#792), and every other one as a JPEG.
    pub(super) fn from_pixels(picture: &image::DynamicImage) -> Result<Self, String> {
        let see_through = picture
            .color()
            .has_alpha()
            .then(|| picture.to_rgba8())
            .filter(|pixels| pixels.pixels().any(|pixel| pixel[3] < u8::MAX));
        let Some(pixels) = see_through else {
            return Ok(Self::with_body(
                picture,
                encode_jpeg(picture, 88)?,
                "image/jpeg",
            ));
        };
        let mut png = Vec::new();
        pixels
            .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        Ok(Self::with_body(picture, png, "image/png"))
    }

    pub(super) fn with_body(
        picture: &image::DynamicImage,
        bytes: Vec<u8>,
        mime: &'static str,
    ) -> Self {
        Self {
            bytes,
            mime,
            width: picture.width(),
            height: picture.height(),
            thumbnail: thumbnail_jpeg(picture),
        }
    }
}

/// Uploads the photo body as inline image media with its actual MIME type.
pub(super) async fn prepare_photo(
    client: &Client,
    photo: InlinePhoto,
    uploading: Option<&Uploading>,
) -> Result<Prepared, String> {
    let InlinePhoto {
        bytes,
        mime,
        width,
        height,
        thumbnail,
    } = photo;
    let upload = upload_media(client, bytes.clone(), MediaType::Image, uploading).await?;
    let mime = mime.to_owned();
    let mut options = ImageOptions::default().with_mimetype(mime.clone());
    options.jpeg_thumbnail = thumbnail.clone().map(Into::into);
    let mut message = image_message(upload, options);
    if let Some(image) = message.image_message.as_option_mut() {
        image.width = Some(width);
        image.height = Some(height);
    }
    Ok(Prepared {
        message,
        content: Content::Image {
            motion: None,
            caption: None,
            media: media(
                Some(&mime),
                Some(bytes.len() as u64),
                Some(width),
                Some(height),
            ),
        },
        thumbnail,
        bytes,
        mime,
        file_name: None,
    })
}

/// Uploads a file and builds its message.
pub(super) async fn prepare_media(
    client: &Client,
    bytes: Vec<u8>,
    mime: &str,
    file_name: Option<&str>,
    gif: bool,
    uploading: Option<&Uploading>,
) -> Result<Prepared, String> {
    let is_picture = matches!(
        mime,
        "image/jpeg" | "image/png" | "image/webp" | "image/bmp" | "image/tiff"
    );
    if is_picture {
        let photo = tokio::task::spawn_blocking(move || InlinePhoto::from_file(bytes))
            .await
            .map_err(|error| error.to_string())??;
        return prepare_photo(client, photo, uploading).await;
    }
    let size = bytes.len() as u64;
    let mime_owned = mime.to_owned();
    if whatsapp_video_mime(mime) {
        // The picture, size, and length phones show before downloading it.
        // Reading a second of frames takes a moment, so off the runtime.
        let poster = {
            let bytes = bytes.clone();
            tokio::task::spawn_blocking(move || crate::animation::poster(&bytes))
                .await
                .ok()
                .flatten()
        };
        let thumbnail = poster
            .as_ref()
            .and_then(|poster| poster.picture.clone())
            .and_then(|picture| thumbnail_jpeg(&image::DynamicImage::ImageRgb8(picture)));
        let size_in_pixels = poster.as_ref().map(|poster| (poster.width, poster.height));
        let seconds = poster.as_ref().map(|poster| poster.seconds);
        let upload = upload_media(client, bytes.clone(), MediaType::Video, uploading).await?;
        let mut message = video_message(upload, {
            let mut options = VideoOptions::default()
                .with_mimetype(mime_owned.clone())
                .with_gif_playback(gif);
            options.jpeg_thumbnail = thumbnail.clone().map(Into::into);
            options.duration_seconds = seconds;
            options
        });
        if let (Some(video), Some((width, height))) =
            (message.video_message.as_option_mut(), size_in_pixels)
        {
            video.width = Some(width);
            video.height = Some(height);
        }
        return Ok(Prepared {
            message,
            content: Content::Video {
                caption: None,
                media: media(
                    Some(&mime_owned),
                    Some(size),
                    size_in_pixels.map(|(width, _)| width),
                    size_in_pixels.map(|(_, height)| height),
                ),
                seconds,
                gif,
                note: false,
            },
            thumbnail,
            bytes,
            mime: mime_owned,
            file_name: file_name.map(str::to_owned),
        });
    }
    if let Some(audio_mime) = whatsapp_audio_mime(mime) {
        let mime_owned = audio_mime.to_owned();
        let upload = upload_media(client, bytes.clone(), MediaType::Audio, uploading).await?;
        let message = audio_message(
            upload,
            AudioOptions::default()
                .with_mimetype(mime_owned.clone())
                .with_ptt(false),
        );
        return Ok(Prepared {
            message,
            content: Content::Audio {
                media: media(Some(&mime_owned), Some(size), None, None),
                seconds: None,
                voice_note: false,
                waveform: Vec::new(),
            },
            thumbnail: None,
            bytes,
            mime: mime_owned,
            file_name: file_name.map(str::to_owned),
        });
    }
    prepare_document(client, bytes, mime, file_name, uploading).await
}

/// Uploads a file as a document: its own bytes, name and type, whatever it
/// holds, so a picture keeps its quality, transparency and metadata.
pub(super) async fn prepare_document(
    client: &Client,
    bytes: Vec<u8>,
    mime: &str,
    file_name: Option<&str>,
    uploading: Option<&Uploading>,
) -> Result<Prepared, String> {
    let size = bytes.len() as u64;
    let mime_owned = mime.to_owned();
    let upload = upload_media(client, bytes.clone(), MediaType::Document, uploading).await?;
    let name = file_name.unwrap_or("file").to_owned();
    let message = document_message(
        upload,
        DocumentOptions::default()
            .with_mimetype(mime_owned.clone())
            .with_file_name(name.clone())
            .with_title(name.clone()),
    );
    Ok(Prepared {
        message,
        content: Content::Document {
            media: media(Some(&mime_owned), Some(size), None, None),
            file_name: name.clone(),
            caption: None,
            pages: None,
        },
        thumbnail: None,
        bytes,
        mime: mime_owned,
        file_name: Some(name),
    })
}

/// Takes the chat's next place in a line of sends: the first value resolves
/// once the send queued before it has gone out or failed, and the second goes
/// in its `Command::Outbound` for the one queued after.
pub(super) fn take_turn(
    line: &mut HashMap<ChatId, oneshot::Receiver<()>>,
    generation: u64,
    chat: &ChatId,
) -> (Option<oneshot::Receiver<()>>, SendTurn) {
    let (previous, done) = join_line(line, chat);
    let turn = SendTurn {
        done,
        generation,
        gate: UploadGate::default(),
    };
    (previous, turn)
}

/// Joins the end of a chat's line: the receiver resolves once the one before
/// is done, and dropping the sender tells the one after.
pub(super) fn join_line(
    line: &mut HashMap<ChatId, oneshot::Receiver<()>>,
    chat: &ChatId,
) -> (Option<oneshot::Receiver<()>>, oneshot::Sender<()>) {
    let (done, next) = oneshot::channel();
    (line.insert(chat.clone(), next), done)
}
