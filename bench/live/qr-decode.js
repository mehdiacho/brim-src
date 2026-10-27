// Reads a QR code from a raw 8-bit greyscale image and prints its text (fake-phone.ps1 uses it on
// a screenshot of the pairing window). Needs @zxing/library, from any node_modules folder:
//   node qr-decode.js <image.raw> <width> <height> <path to @zxing/library>
const [file, w, h, lib] = process.argv.slice(2);
const Z = require(lib);
const lum = new Uint8ClampedArray(require('fs').readFileSync(file));
const bmp = new Z.BinaryBitmap(new Z.HybridBinarizer(new Z.RGBLuminanceSource(lum, +w, +h)));
try {
  process.stdout.write(new Z.QRCodeReader().decode(bmp, new Map([[Z.DecodeHintType.TRY_HARDER, true]])).getText());
} catch (e) {
  console.error('no QR code found: ' + e.constructor.name);
  process.exit(1);
}
