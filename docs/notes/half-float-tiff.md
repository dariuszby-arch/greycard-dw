# Read half-float TIFF pictures

TIFF stores sample format independently of sample depth. The `image` TIFF adapter refuses binary16 floating-point samples, even at small sizes. Greycard uses its existing TIFF library to read binary16 RGB, RGBA, and black-is-zero grayscale samples and widen them to the editor's linear floating-point format. The shared decoder serves the editor and previews and keeps their orientation and embedded profile handling.

Interleaved samples are widened within the output buffer. TIFFs with separate color planes use a temporary half-float frame for interleaving. The filmstrip and selection preview reuse the decoded float RGB buffer when it already has the channels they need. The tests cover the embedded profile, orientation, values above 1.0, planar samples, and a 12,000 × 8,000 RGB image.
