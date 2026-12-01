# Third-party code in Documents

PDFs are drawn, searched and read (text, outline, links, passwords, reading colours) with
[PdfCraft](https://github.com/storytold/pdfcraft)'s `pdfcraft-render` crate, used as a library
(MIT OR Apache-2.0, `LICENSE-MIT` and `LICENSE-APACHE` in its repository). It builds on forks of
hayro (https://github.com/storytold/craft-libs) and on patched copies of lopdf, vello_common and
vello_cpu, which are kept unchanged in `apps/vendor/` with their licences.

The ArtCraft and PdfCraft names and logos are not used here.

The same renderer, through the shared `pdf-core` crate, draws PDFs in the browser's own viewer
(`browser-wpe/src/pdf.rs`).
