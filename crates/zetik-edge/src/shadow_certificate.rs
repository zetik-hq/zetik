//! Issuance and storage of the optical equivalence certificate of a shadow campaign.
//!
//! A certificate is issued once, when its campaign is closed, while the raw streams
//! are still stored. If that issuance fails, the purge check issues the certificate
//! before it deletes any raw stream, and keeps the streams until it can. The model, the PDF and the sample images of every label structure
//! are written to their own directory beside the database, so they outlive the purge
//! of the raw streams. Later calls return the stored files unchanged.
//!
//! The certificate reports the stored verdicts. The layer table and the rasters of
//! each sample capture are computed again at issuance from its stored stream.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use tracing::{Level, event};
use zetik_migrate::{
    Certificate, CertificateCapture, CertificateScope, CertificateSink, Equivalence, LayerResult,
    LegacyLanguage, Tolerances, build_certificate, import, interpret, render_ir,
};
use zetik_render::Bitmap1Bit;

use crate::clock::format_unix_ms_rfc3339;
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::server::EdgeServer;
use crate::shadow::{
    DEFAULT_SHADOW_SINK_DPI, ShadowCampaignRecord, ShadowCampaignStatus, ShadowLanguage,
    ShadowVerdict,
};
use crate::shadow_campaign::{parse_shadow_stream, shadow_head_profile, shadow_import_options};
use crate::shadow_certificate_pdf::{
    OVERLAY_PALETTE, Overlay, SampleRasters, difference_overlay, render_certificate_pdf,
};
use crate::store::EdgeStore;

/// Name of the directory, beside the database file, holding issued certificates.
const CERTIFICATE_DIR_NAME: &str = "shadow-certificates";
/// File name of the serialized certificate model.
const MODEL_FILE_NAME: &str = "certificate.json";
/// File name of the rendered certificate.
const PDF_FILE_NAME: &str = "certificate.pdf";

/// One of the sample images stored for a label structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShadowSampleImage {
    /// Reference raster drawn by the legacy interpreter.
    Reference,
    /// Raster of the imported document drawn by the Zetik engine.
    Zetik,
    /// Overlay of both rasters that colors the dots they disagree on.
    Difference,
}

impl ShadowSampleImage {
    /// Returns the canonical API and file name string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Zetik => "zetik",
            Self::Difference => "difference",
        }
    }

    /// Parses the canonical string representation.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if `raw` names no sample image.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "reference" => Ok(Self::Reference),
            "zetik" => Ok(Self::Zetik),
            "difference" => Ok(Self::Difference),
            other => Err(EdgeError::BadRequest(format!(
                "unknown sample image `{other}`; expected reference, zetik, or difference"
            ))),
        }
    }
}

impl EdgeServer {
    /// Issues the optical equivalence certificate of a closed shadow campaign.
    ///
    /// The certificate, its PDF and one set of sample images per label structure are
    /// stored; they are not deleted when the raw streams are purged. A campaign has
    /// one certificate: a second call returns the stored one.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] below the Enterprise edition,
    /// [`EdgeError::NotFound`] if the campaign does not exist, and
    /// [`EdgeError::Conflict`] if it is still open or if its raw streams were purged
    /// before a certificate was issued.
    pub fn issue_shadow_certificate(&self, campaign_id: &str) -> Result<Certificate, EdgeError> {
        self.require_certificate_capability()?;
        let campaign = self.store().get_shadow_campaign(campaign_id)?;
        self.ensure_shadow_certificate(&campaign)
    }

    /// Closes a shadow campaign and issues its certificate.
    ///
    /// Closing an already closed campaign changes nothing. A certificate that cannot
    /// be issued does not undo the closing: the failure is logged, the raw streams
    /// are kept past the purge delay, and the purge check issues the certificate as
    /// soon as it can.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no campaign has this identifier.
    pub fn close_shadow_campaign(
        &self,
        campaign_id: &str,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        let campaign = self.store().close_shadow_campaign(campaign_id)?;
        if let Err(err) = self.ensure_shadow_certificate(&campaign) {
            event!(
                Level::WARN,
                campaign_id = %campaign.id,
                error = %err,
                "certificate of a closed shadow campaign was not issued"
            );
        }
        Ok(campaign)
    }

    /// Returns the certificate of a closed campaign, issuing it if none is stored.
    ///
    /// The license policy is not checked: the purge needs a certificate to exist
    /// whatever the edition, and reading a certificate stays an Enterprise route.
    pub(crate) fn ensure_shadow_certificate(
        &self,
        campaign: &ShadowCampaignRecord,
    ) -> Result<Certificate, EdgeError> {
        let store = self.store();
        if campaign.status != ShadowCampaignStatus::Closed {
            return Err(EdgeError::Conflict(format!(
                "shadow campaign `{}` is open; close it before issuing its certificate",
                campaign.id
            )));
        }
        let directory = certificate_dir(&store, campaign)?;
        if let Some(stored) = read_stored_model(&directory)? {
            return Ok(stored);
        }
        if campaign.raw_purged_at.is_some() {
            return Err(EdgeError::Conflict(format!(
                "the raw streams of shadow campaign `{}` were purged before a certificate was \
                 issued",
                campaign.id
            )));
        }

        let issued_at = format_unix_ms_rfc3339(self.now_unix_ms());
        let (mut certificate, sample_sources) = build_model(&store, campaign, issued_at)?;

        let mut samples = Vec::with_capacity(certificate.structures.len());
        for structure in &mut certificate.structures {
            let Some(&language) = sample_sources.get(&structure.sample_sha256) else {
                continue;
            };
            let stream = store.read_shadow_capture_stream(&structure.sample_sha256)?;
            let (rasters, layers) =
                render_sample(structure.index, language, structure.dpi, &stream);
            structure.sample_layers = layers;
            samples.push(rasters);
        }

        let pdf = render_certificate_pdf(&certificate, &samples);
        write_certificate(&directory, &certificate, &pdf, &samples)?;
        // Another call may have issued first: the stored certificate is the one.
        read_stored_model(&directory)?.ok_or_else(|| {
            EdgeError::Storage(format!(
                "certificate of shadow campaign `{}` was not stored",
                campaign.id
            ))
        })
    }

    /// Returns the issued certificate of a shadow campaign.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] below the Enterprise edition and
    /// [`EdgeError::NotFound`] if the campaign does not exist or has no certificate.
    pub fn shadow_certificate(&self, campaign_id: &str) -> Result<Certificate, EdgeError> {
        let directory = self.issued_certificate_dir(campaign_id)?;
        read_stored_model(&directory)?.ok_or_else(|| no_certificate(campaign_id))
    }

    /// Returns the PDF of the issued certificate of a shadow campaign.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] below the Enterprise edition and
    /// [`EdgeError::NotFound`] if the campaign does not exist or has no certificate.
    pub fn shadow_certificate_pdf(&self, campaign_id: &str) -> Result<Vec<u8>, EdgeError> {
        let directory = self.issued_certificate_dir(campaign_id)?;
        read_optional(&directory.join(PDF_FILE_NAME))?.ok_or_else(|| no_certificate(campaign_id))
    }

    /// Returns one stored sample image of a label structure, as PNG.
    ///
    /// `structure` is the index printed in the certificate, starting at 1.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] below the Enterprise edition and
    /// [`EdgeError::NotFound`] if the campaign, its certificate, or the image does not
    /// exist. An image is missing when the sample stream could not be rendered.
    pub fn shadow_certificate_sample(
        &self,
        campaign_id: &str,
        structure: u32,
        image: ShadowSampleImage,
    ) -> Result<Vec<u8>, EdgeError> {
        let directory = self.issued_certificate_dir(campaign_id)?;
        read_optional(&directory.join(sample_file_name(structure, image)))?.ok_or_else(|| {
            EdgeError::NotFound(format!(
                "shadow campaign `{campaign_id}` has no {} image for label structure {structure}",
                image.as_str()
            ))
        })
    }

    fn require_certificate_capability(&self) -> Result<(), EdgeError> {
        self.require_capability(EdgeCapability::ShadowCampaigns, "shadow certificates")
    }

    fn issued_certificate_dir(&self, campaign_id: &str) -> Result<PathBuf, EdgeError> {
        self.require_certificate_capability()?;
        let store = self.store();
        let campaign = store.get_shadow_campaign(campaign_id)?;
        certificate_dir(&store, &campaign)
    }
}

fn no_certificate(campaign_id: &str) -> EdgeError {
    EdgeError::NotFound(format!(
        "shadow campaign `{campaign_id}` has no certificate"
    ))
}

/// Returns the directory of the certificate of `campaign`.
///
/// The path is built from the stored identifier, never from a request value.
fn certificate_dir(
    store: &EdgeStore,
    campaign: &ShadowCampaignRecord,
) -> Result<PathBuf, EdgeError> {
    let safe = !campaign.id.is_empty()
        && campaign
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !safe {
        return Err(EdgeError::Storage(format!(
            "shadow campaign identifier `{}` cannot name a directory",
            campaign.id
        )));
    }
    Ok(certificate_root(store).join(&campaign.id))
}

fn certificate_root(store: &EdgeStore) -> PathBuf {
    store
        .shadow_capture_dir()
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(CERTIFICATE_DIR_NAME)
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, EdgeError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn read_stored_model(directory: &Path) -> Result<Option<Certificate>, EdgeError> {
    let Some(bytes) = read_optional(&directory.join(MODEL_FILE_NAME))? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|err| EdgeError::Storage(format!("stored certificate is not readable: {err}")))
}

fn sample_file_name(structure: u32, image: ShadowSampleImage) -> String {
    format!("structure-{structure:04}-{}.png", image.as_str())
}

/// Builds the certificate model and maps each capture digest to its language.
fn build_model(
    store: &EdgeStore,
    campaign: &ShadowCampaignRecord,
    issued_at: String,
) -> Result<(Certificate, BTreeMap<String, ShadowLanguage>), EdgeError> {
    let sinks = store.list_shadow_sinks(&campaign.id)?;
    let sink_dpi: BTreeMap<&str, u32> = sinks
        .iter()
        .map(|sink| (sink.id.as_str(), sink.dpi))
        .collect();

    let mut captures = Vec::new();
    let mut languages = BTreeMap::new();
    for capture in store.list_shadow_captures(&campaign.id)? {
        let stream = match store.read_shadow_capture_stream(&capture.sha256) {
            Ok(stream) => stream,
            Err(EdgeError::NotFound(_)) => {
                return Err(EdgeError::Conflict(format!(
                    "raw stream `{}` of shadow campaign `{}` is no longer stored; a certificate \
                     must be issued before the raw streams are purged",
                    capture.sha256, campaign.id
                )));
            }
            Err(err) => return Err(err),
        };
        let outcome = match capture.verdict.as_deref().map(ShadowVerdict::parse) {
            Some(Ok(ShadowVerdict::Equivalent)) => Equivalence::Equivalent,
            Some(Ok(ShadowVerdict::NotEquivalent)) => Equivalence::NotEquivalent,
            // A capture without a readable verdict proves nothing.
            Some(Ok(ShadowVerdict::Incomplete) | Err(_)) | None => Equivalence::Incomplete,
        };
        let dpi = capture
            .sink_id
            .as_deref()
            .and_then(|sink_id| sink_dpi.get(sink_id).copied())
            .unwrap_or(DEFAULT_SHADOW_SINK_DPI);
        languages.insert(capture.sha256.clone(), capture.language);
        captures.push(CertificateCapture {
            sha256: capture.sha256,
            captured_at: capture.captured_at,
            dpi,
            outcome,
            stream: parse_shadow_stream(capture.language, &stream),
        });
    }

    let scope = CertificateScope {
        campaign_id: campaign.id.clone(),
        campaign_name: campaign.name.clone(),
        site: campaign.site_id.clone(),
        opened_at: campaign.opened_at.clone(),
        closed_at: campaign.closed_at.clone().unwrap_or_default(),
        issued_at,
        sinks: sinks
            .iter()
            .map(|sink| CertificateSink {
                name: sink.name.clone(),
                tcp_port: sink.tcp_port,
                dpi: sink.dpi,
                language: match sink.language {
                    ShadowLanguage::Zpl => LegacyLanguage::Zpl,
                    ShadowLanguage::Tspl => LegacyLanguage::Tspl,
                },
            })
            .collect(),
    };
    Ok((
        build_certificate(scope, Tolerances::default(), captures),
        languages,
    ))
}

/// Draws both rasters of a sample capture and returns its layer table.
fn render_sample(
    structure: u32,
    language: ShadowLanguage,
    dpi: u32,
    stream: &[u8],
) -> (SampleRasters, Vec<LayerResult>) {
    let mut rasters = SampleRasters {
        structure,
        reference: None,
        zetik: None,
        note: None,
    };
    let Some(profile) = shadow_head_profile(dpi) else {
        rasters.note = Some(format!(
            "print density {dpi} dpi is not supported by the comparison"
        ));
        return (rasters, Vec::new());
    };
    let parsed = parse_shadow_stream(language, stream);
    let mut notes = Vec::new();
    match interpret(&parsed, profile) {
        Ok(reference) => rasters.reference = Some(reference.raster),
        Err(err) => notes.push(format!("the reference raster could not be drawn ({err})")),
    }
    let mut layers = Vec::new();
    match import(&parsed, &shadow_import_options(stream, profile)) {
        Ok(imported) => {
            if let Some(verdict) = &imported.report.verdict {
                layers.clone_from(&verdict.layers);
            }
            match render_ir(&imported, profile) {
                Ok(render) => rasters.zetik = Some(render.raster),
                Err(err) => notes.push(format!("the Zetik raster could not be drawn ({err})")),
            }
        }
        Err(err) => notes.push(format!("the stream could not be imported ({err})")),
    }
    if !notes.is_empty() {
        rasters.note = Some(notes.join("; "));
    }
    (rasters, layers)
}

/// Writes the certificate files to a staging directory, then renames it in place.
fn write_certificate(
    directory: &Path,
    certificate: &Certificate,
    pdf: &[u8],
    samples: &[SampleRasters],
) -> Result<(), EdgeError> {
    let root = directory.parent().unwrap_or_else(|| Path::new(""));
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let staging = root.join(format!(".staging-{name}"));
    fs::create_dir_all(root)?;
    match fs::remove_dir_all(&staging) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    fs::create_dir(&staging)?;

    let model = serde_json::to_vec_pretty(certificate)
        .map_err(|err| EdgeError::Storage(format!("certificate serialization failed: {err}")))?;
    fs::write(staging.join(MODEL_FILE_NAME), model)?;
    fs::write(staging.join(PDF_FILE_NAME), pdf)?;
    for sample in samples {
        if let Some(reference) = &sample.reference {
            let name = sample_file_name(sample.structure, ShadowSampleImage::Reference);
            fs::write(staging.join(name), encode_raster_png(reference)?)?;
        }
        if let Some(zetik) = &sample.zetik {
            let name = sample_file_name(sample.structure, ShadowSampleImage::Zetik);
            fs::write(staging.join(name), encode_raster_png(zetik)?)?;
        }
        if let (Some(reference), Some(zetik)) = (&sample.reference, &sample.zetik) {
            let name = sample_file_name(sample.structure, ShadowSampleImage::Difference);
            let overlay = difference_overlay(reference, zetik);
            fs::write(staging.join(name), encode_overlay_png(&overlay)?)?;
        }
    }

    match fs::rename(&staging, directory) {
        Ok(()) => Ok(()),
        // A concurrent call stored its certificate first; keep that one.
        Err(_) if directory.join(MODEL_FILE_NAME).is_file() => {
            fs::remove_dir_all(&staging)?;
            Ok(())
        }
        Err(err) => Err(err.into()),
    }
}

fn png_error(err: &png::EncodingError) -> EdgeError {
    EdgeError::Storage(format!("PNG encoding failed: {err}"))
}

/// Encodes a raster as a 1-bit grayscale PNG.
fn encode_raster_png(bitmap: &Bitmap1Bit) -> Result<Vec<u8>, EdgeError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, bitmap.width_dots(), bitmap.height_dots());
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let mut writer = encoder.write_header().map_err(|err| png_error(&err))?;
        // A set bit is a heated dot; PNG grayscale reads 0 as black.
        let inverted: Vec<u8> = bitmap.as_bytes().iter().map(|&b| !b).collect();
        writer
            .write_image_data(&inverted)
            .map_err(|err| png_error(&err))?;
    }
    Ok(out)
}

/// Encodes a difference overlay as a 2-bit indexed PNG.
fn encode_overlay_png(overlay: &Overlay) -> Result<Vec<u8>, EdgeError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, overlay.width, overlay.height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Two);
        encoder.set_palette(OVERLAY_PALETTE.to_vec());
        let mut writer = encoder.write_header().map_err(|err| png_error(&err))?;
        writer
            .write_image_data(&overlay.data)
            .map_err(|err| png_error(&err))?;
    }
    Ok(out)
}
