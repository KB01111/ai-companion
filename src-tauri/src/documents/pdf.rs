//! Windows owns PDF decoding. Pages render at <=1600x1600, at most 20 pages/45 seconds.
use super::*;
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
};

pub struct Page {
    pub number: u32,
    pub png: Vec<u8>,
    pub text: String,
    pub has_text: bool,
}
pub fn pages(bytes: &[u8], cancel: &CancellationToken) -> AppResult<Vec<Page>> {
    check(cancel)?;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: pairs with the successful `RoInitialize(RO_INIT_MULTITHREADED)` on this thread.
            unsafe {
                RoUninitialize();
            }
        }
    }
    // SAFETY: initializes WinRT MTA on this worker thread; `RPC_E_CHANGED_MODE` leaves the existing apartment untouched.
    let _apartment = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        Ok(()) => Some(Apartment),
        Err(e) if e.code().0 == 0x80010106u32 as i32 => None,
        Err(_) => return Err(invalid()),
    };
    let started = std::time::Instant::now();
    // Poll WinRT operations so cancellation/timeout calls Cancel before draining the OS work.
    macro_rules! wait {
        ($operation:expr) => {{
            let operation = $operation.map_err(|_| invalid())?;
            loop {
                if operation.Status().map_err(|_| invalid())?.0 != 0 {
                    break;
                }
                if cancel.is_cancelled() || started.elapsed() > std::time::Duration::from_secs(45) {
                    let _ = operation.Cancel();
                    let _ = operation.join();
                    return Err(AppError::InvalidInput(
                        "PDF processing cancelled or exceeded 45 seconds. Try a smaller PDF.".into(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            operation.join().map_err(|_| invalid())?
        }};
    }
    let input = InMemoryRandomAccessStream::new().map_err(|_| invalid())?;
    let writer = DataWriter::CreateDataWriter(&input).map_err(|_| invalid())?;
    writer.WriteBytes(bytes).map_err(|_| invalid())?;
    wait!(writer.StoreAsync());
    writer.DetachStream().map_err(|_| invalid())?;
    input.Seek(0).map_err(|_| invalid())?;
    let document = wait!(PdfDocument::LoadFromStreamAsync(&input));
    #[cfg(test)]
    testing::entered(bytes, cancel);
    check(cancel)?;
    if document.IsPasswordProtected().map_err(|_| invalid())? {
        return Err(invalid());
    }
    let count = document.PageCount().map_err(|_| invalid())?;
    if count == 0 || count > 20 {
        return Err(invalid());
    }
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    let mut pages = Vec::new();
    let mut total = 0usize;
    for i in 0..count {
        check(cancel)?;
        let page = document.GetPage(i).map_err(|_| invalid())?;
        let size = page.Size().map_err(|_| invalid())?;
        if !size.Width.is_finite() || !size.Height.is_finite() || size.Width <= 0.0 || size.Height <= 0.0 {
            return Err(invalid());
        }
        let scale = (1600.0 / size.Width.max(size.Height)).min(2.0);
        let options = PdfPageRenderOptions::new().map_err(|_| invalid())?;
        options.SetDestinationWidth((size.Width * scale).ceil().clamp(1.0, 1600.0) as u32).map_err(|_| invalid())?;
        options.SetDestinationHeight((size.Height * scale).ceil().clamp(1.0, 1600.0) as u32).map_err(|_| invalid())?;
        let output = InMemoryRandomAccessStream::new().map_err(|_| invalid())?;
        wait!(page.RenderWithOptionsToStreamAsync(&output, &options));
        page.Close().map_err(|_| invalid())?;
        let length = output.Size().map_err(|_| invalid())?;
        total = total.checked_add(length as usize).ok_or_else(invalid)?;
        if length > 4 * 1024 * 1024 || total > 32 * 1024 * 1024 {
            return Err(invalid());
        }
        let reader =
            DataReader::CreateDataReader(&output.GetInputStreamAt(0).map_err(|_| invalid())?).map_err(|_| invalid())?;
        wait!(reader.LoadAsync(length as u32));
        let mut png = vec![0; length as usize];
        reader.ReadBytes(&mut png).map_err(|_| invalid())?;
        // Windows can round render dimensions up (1601px observed with a 1600px request).
        // Validate decoder bounds and normalize before OCR and before returning provider pixels.
        let png = crate::storage::asset_preview::pdf_page(&png)?;
        let normalized = InMemoryRandomAccessStream::new().map_err(|_| invalid())?;
        let writer = DataWriter::CreateDataWriter(&normalized).map_err(|_| invalid())?;
        writer.WriteBytes(&png).map_err(|_| invalid())?;
        wait!(writer.StoreAsync());
        writer.DetachStream().map_err(|_| invalid())?;
        normalized.Seek(0).map_err(|_| invalid())?;
        let decoder = wait!(BitmapDecoder::CreateAsync(&normalized));
        let bitmap = wait!(decoder.GetSoftwareBitmapAsync());
        let bitmap = SoftwareBitmap::Convert(&bitmap, BitmapPixelFormat::Gray8).map_err(|_| invalid())?;
        let text = if let Some(engine) = &engine {
            wait!(engine.RecognizeAsync(&bitmap)).Text().map_err(|_| invalid())?.to_string()
        } else {
            String::new()
        };
        bitmap.Close().map_err(|_| invalid())?;
        let has_text = !text.trim().is_empty();
        pages.push(Page {number:i+1,png,has_text,text:if !has_text {"No local text recognized. Use Describe attachment with an OpenAI vision service for visual context; Windows OCR requires an installed recognition language.".into()} else {text}});
    }
    Ok(pages)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    struct Pause {
        bytes: Vec<u8>,
        entered: tokio::sync::oneshot::Sender<CancellationToken>,
        release: std::sync::mpsc::Receiver<()>,
    }
    static NEXT: std::sync::Mutex<Option<Pause>> = std::sync::Mutex::new(None);
    pub(crate) fn pause_next(
        bytes: &[u8],
    ) -> (tokio::sync::oneshot::Receiver<CancellationToken>, std::sync::mpsc::Sender<()>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        *NEXT.lock().unwrap() = Some(Pause { bytes: bytes.to_vec(), entered: tx, release: wait });
        (rx, release)
    }
    pub(crate) fn entered(bytes: &[u8], cancel: &CancellationToken) {
        let pause = {
            let mut next = NEXT.lock().unwrap();
            if next.as_ref().is_some_and(|p| p.bytes == bytes) {
                next.take()
            } else {
                None
            }
        };
        if let Some(pause) = pause {
            if pause.entered.send(cancel.clone()).is_ok() {
                let _ = pause.release.recv_timeout(std::time::Duration::from_secs(3));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn fixture() -> Vec<u8> {
        let content = "BT /F1 24 Tf 40 200 Td (HELLO LOCAL PAGE) Tj ET";
        let objects=["<< /Type /Catalog /Pages 2 0 R >>".to_string(),"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),format!("<< /Length {} >>\nstream\n{content}\nendstream",content.len())];
        let mut pdf = "%PDF-1.4\n".to_string();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n{xref}\n%%EOF\n"));
        pdf.into_bytes()
    }
    #[test]
    fn owned_pdf_fixture_renders_bounded_pages_with_local_ocr_and_clear_provenance() {
        let bytes = fixture();
        let rendered = pages(&bytes, &CancellationToken::new()).unwrap();
        assert_eq!(rendered.len(), 1);
        assert_eq!(rendered[0].number, 1);
        let image = image::load_from_memory(&rendered[0].png).unwrap();
        assert!(
            image.width() <= 1600 && image.height() <= 1600,
            "rendered dimensions {}x{}",
            image.width(),
            image.height()
        );
        assert!(!rendered[0].text.trim().is_empty());
        let text = extract("owned.pdf", "application/pdf", &bytes, &CancellationToken::new()).unwrap();
        assert!(text.contains("owned.pdf") && text.contains("Page 1") && text.contains("OCR observation"));
        assert!(pages(b"%PDF-malformed", &CancellationToken::new()).is_err());
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(pages(&bytes, &cancel).is_err());
    }
}
