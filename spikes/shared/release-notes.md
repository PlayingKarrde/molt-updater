# ShareX 17.0.0

The biggest release in two years. **Upgrading is recommended** for everyone on 16.x.

## Highlights

- New *capture overlay* with per-monitor scaling
- Uploads resume after a network drop
- Portable builds now keep settings next to the executable
- Faster OCR, roughly **3x** on large screenshots

## Breaking changes

1. The `--silent` flag was renamed to `--quiet`
2. Custom uploaders must declare a `Version` field
3. Windows 8.1 is no longer supported

## Fixes

- Fixed a crash when the clipboard holds an image larger than 64 MB
- Fixed hotkeys not registering after resume from sleep
- Fixed ~~duplicate~~ missing history entries on first start
- The tray icon no longer flickers on high-DPI displays

## Configuration

Add this to `ApplicationConfig.json` to keep the old behaviour:

```json
{
  "CaptureOverlay": false,
  "ResumeUploads": true
}
```

## Thanks

Thanks to everyone who reported issues. See the
[full changelog](https://github.com/ShareX/ShareX/compare/v16.1.0...v17.0.0)
and the [migration guide](https://getsharex.com/docs/migration) for details.

> Checksums are published with every asset.
