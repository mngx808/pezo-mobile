# Pezo Mobile — Permanent Release Signing & In-Place Updates

> **For every AI agent, model, or developer working on `mngx808/pezo-mobile`:**
> The permanent Android release signing key is **already configured in GitHub Actions Secrets**.
> Do **NOT** search the local machine for a `.jks` file, and do **NOT** overwrite or regenerate these secrets — overwriting them would break automatic in-place updates for users.

## Configured GitHub Actions Secrets (`mngx808/pezo-mobile`)
Managed under **Repository Settings → Secrets and variables → Actions** and loaded automatically by [`.github/workflows/pezo-mobile-ci.yml`](.github/workflows/pezo-mobile-ci.yml):

- `RELEASE_KEYSTORE_BASE64` — Base64-encoded RSA-2048 release keystore (`app/release.jks` at build time, cleaned up after build)
- `KEYSTORE_PASSWORD` — Keystore password
- `KEY_ALIAS` — Key alias (`pezo`)
- `KEY_PASSWORD` — Key password

## Permanent Certificate Identity
- **Package ID (`applicationId`):** `ai.pezodev` (exact 10 ASCII bytes required for Termux relocation — never change)
- **Owner / Issuer:** `CN=Pezo Mobile, O=Pezo, C=EG`
- **Validity:** `2020-01-01` to `2047-05-19`
- **SHA-256 Fingerprint:** `36:4E:40:08:50:95:73:EA:C3:89:6E:99:55:46:AA:56:7C:02:6C:E3:1D:3D:89:FD:DF:5C:D5:32:43:0D:16:AC`
- **First release signed with this permanent key:** `v2.0.3` (`version_code: 203`)

## How to Ship Future Updates (Automatic In-Place Upgrade)
1. Increment `version_code` (strictly higher than previous) and `version_name` in `version.json`.
2. Update the APK filename and `versionName` check in `.github/workflows/pezo-mobile-ci.yml`.
3. Keep `useLegacyPackaging = false` (`extractNativeLibs = false`) and 16 KB alignment intact, and keep `pezo_core` packaged at `assets/bin/pezo_core.xz`.
4. Push `main` and push a new tag (e.g., `git tag v2.0.4 && git push origin v2.0.4`).
5. GitHub Actions automatically signs the Release APK with the permanent keystore from GitHub Secrets and publishes it to GitHub Releases. Users can tap the new APK and update directly on top of `v2.0.3`+ without uninstalling.
