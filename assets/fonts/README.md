# Fonts

IBM Plex, from IBM's official upstream repository (https://github.com/IBM/plex).
Licensed under the SIL Open Font License 1.1, see OFL.txt (the LICENSE.txt of the release).

| File | Release | Path in the release zip |
| --- | --- | --- |
| IBMPlexSans-Regular.ttf | @ibm/plex-sans@1.3.6 | ibm-plex-sans/fonts/complete/ttf/ |
| IBMPlexSans-Medium.ttf | @ibm/plex-sans@1.3.6 | ibm-plex-sans/fonts/complete/ttf/ |
| IBMPlexSans-SemiBold.ttf | @ibm/plex-sans@1.3.6 | ibm-plex-sans/fonts/complete/ttf/ |
| IBMPlexMono-Regular.ttf | @ibm/plex-mono@2.5.0 | ibm-plex-mono/fonts/complete/ttf/ |
| IBMPlexSansHebrew-Regular.ttf | @ibm/plex-sans-hebrew@1.1.0 | ibm-plex-sans-hebrew/fonts/complete/ttf/ |
| IBMPlexSansArabic-Regular.ttf | @ibm/plex-sans-arabic@1.1.0 | ibm-plex-sans-arabic/fonts/complete/ttf/ |

Downloads:

- https://github.com/IBM/plex/releases/download/%40ibm/plex-sans%401.3.6/ibm-plex-sans.zip (sha256 a52bd405930040a6bfdb5c8aff67f1b7205538999986e2186d8f8895ca6a5de1)
- https://github.com/IBM/plex/releases/download/%40ibm/plex-mono%402.5.0/ibm-plex-mono.zip (sha256 6d23f01257663d8cc49a0d64c22ced630b79e0e2a0ac08a0da86e9a38bbc481c)
- https://github.com/IBM/plex/releases/download/%40ibm%2Fplex-sans-hebrew%401.1.0/ibm-plex-sans-hebrew.zip (sha256 d7d490b8a767b972a7f361055fdcf60ad7cb7c270b38ff1bf859562a021369fd)
- https://github.com/IBM/plex/releases/download/%40ibm%2Fplex-sans-arabic%401.1.0/ibm-plex-sans-arabic.zip (sha256 f03915581aea37d82792c188b08064023a73494d679b8e19f85f5971db714013)

The LICENSE.txt of the Hebrew and Arabic releases is the same text as OFL.txt.
The window uses them only as fallbacks after Plex Sans, so the names and
notes of Hebrew and Arabic texts show real letters. egui has no bidi and
no shaping: Hebrew shows in stored order and Arabic letters are not joined.

The files are unchanged. The app embeds them with include_bytes!.
