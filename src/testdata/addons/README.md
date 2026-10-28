# Signature fixtures for `trust.rs` and `store.rs`

Three copies of the same 1.5 KB do-nothing exe, built from `tiny.rs`:

| File | Signed by |
|---|---|
| `good.exe` | Brim's release certificate (`packaging\Brim.cer`), timestamped |
| `other.exe` | a throwaway certificate, also called `CN=Mehdi Acho`, whose key was never saved |
| `unsigned.exe` | nobody |

`other.cer` is the throwaway certificate's public half. The tests pin it to check the path most PCs
take, where the signer's root isn't installed.

How they were made (2026-10-28), in pwsh:

```
rustc --edition 2024 -C opt-level=z -C panic=abort -C strip=symbols -C link-arg=/ENTRY:mainCRTStartup -C link-arg=/NODEFAULTLIB -C link-arg=/SUBSYSTEM:CONSOLE tiny.rs -o tiny.exe
signtool sign /fd SHA256 /f ~\.secrets\brim-signing.pfx /p <password> /tr http://timestamp.digicert.com /td SHA256 good.exe
```

`other.exe` was signed with a certificate made in memory by .NET's `CertificateRequest.CreateSelfSigned`
(code-signing EKU), exported to a temporary pfx, used once and deleted. Nothing was added to a
certificate store.
