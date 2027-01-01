# Changelog

## [0.8.3](https://github.com/Seduce0068/openrustbooks/compare/v0.8.2...v0.8.3) (2027-01-01)


### Bug Fixes

* make scripts portable on macOS Bash 3.2 and BSD tools ([#143](https://github.com/Seduce0068/openrustbooks/issues/143)) ([38811c7](https://github.com/Seduce0068/openrustbooks/commit/38811c762cdcfa7e79585537ada80c496a2a6ef6))
* **windows:** guard PermissionsExt in build-android/build-desktop and use split_paths/PATHEXT ([#146](https://github.com/Seduce0068/openrustbooks/issues/146)) ([c5bfd97](https://github.com/Seduce0068/openrustbooks/commit/c5bfd9794df6005dc77e7f87405669b2daf8cf54))
* **windows:** guard unix symlink and handle USERPROFILE/is_absolute in check-distribution-path.rs ([#145](https://github.com/Seduce0068/openrustbooks/issues/145)) ([90bf13f](https://github.com/Seduce0068/openrustbooks/commit/90bf13fd656209a1e9f81fd413bfeeb2b1f45e59))

## [0.8.2](https://github.com/Seduce0068/openrustbooks/compare/v0.8.1...v0.8.2) (2026-12-31)

### Bug Fixes

* **deps:** remove async-openai to resolve RUSTSEC-2026-0733 ([03136e9](https://github.com/Seduce0068/openrustbooks/commit/03136e977a7dc386dcd87bc9137a6a46421c0f00))
* **verify:** fail closed on cargo audit allowlist violations ([#139](https://github.com/Seduce0068/openrustbooks/issues/139)) ([83dff5b](https://github.com/Seduce0068/openrustbooks/commit/83dff5bc878d2fe1ca5de429cc72d8af98d4391d)), refs [#132](https://github.com/Seduce0068/openrustbooks/issues/132)
* **web-novel:** prevent chapter count rollback when cached EPUB is missing ([#124](https://github.com/Seduce0068/openrustbooks/issues/124)) ([5ede51e](https://github.com/Seduce0068/openrustbooks/commit/5ede51ef6a79bf5c03e16bc4f790cad2c72ebc05))
* **web:** remove unused console_error_panic_hook and tracing-wasm deps ([#125](https://github.com/Seduce0068/openrustbooks/issues/125)) ([a623f82](https://github.com/Seduce0068/openrustbooks/commit/a623f82a049a662052af48a1640e177e9699b358))

## [0.8.1](https://github.com/Seduce0068/openrustbooks/compare/v0.8.0...v0.8.1) (2026-12-21)

### Bug Fixes

* **ci:** bound emulator smoke step and adb commands with timeouts ([#108](https://github.com/Seduce0068/openrustbooks/issues/108)) ([52f1ced](https://github.com/Seduce0068/openrustbooks/commit/52f1ced4cf3084938681d5ada1c7ef38476e4f3c))
* **ci:** quote MIME type for adb shell, dump logcat always, exclude AVD from artifact ([#111](https://github.com/Seduce0068/openrustbooks/issues/111)) ([01f7cd5](https://github.com/Seduce0068/openrustbooks/commit/01f7cd571277dfca2af81085810508ea38cc7e77))
* **ci:** set explicit ANDROID_AVD_HOME and pixel_6 device for emulator smoke ([#110](https://github.com/Seduce0068/openrustbooks/issues/110)) ([cb578c1](https://github.com/Seduce0068/openrustbooks/commit/cb578c13ba12855d28a88c3e8ea9f76049739429))
* **gpui-android:** guard duplicate android_main and settle after adb install ([#114](https://github.com/Seduce0068/openrustbooks/issues/114)) ([444cff9](https://github.com/Seduce0068/openrustbooks/commit/444cff9713b9e2dbc431adfe9e9c83f4e8e86c02))
* **gpui-android:** handle full configChanges to avoid NativeActivity relaunch crash ([#113](https://github.com/Seduce0068/openrustbooks/issues/113)) ([04fba3c](https://github.com/Seduce0068/openrustbooks/commit/04fba3c99cc41ed2099927635d3b538cad221f6f))
* **gpui-android:** load openrustbooks_gpui_android JNI library in MainActivity ([#112](https://github.com/Seduce0068/openrustbooks/issues/112)) ([320540e](https://github.com/Seduce0068/openrustbooks/commit/320540e72fb8970a56da580fd3fcb68577a19455))

## [0.8.0](https://github.com/Seduce0068/openrustbooks/compare/v0.7.0...v0.8.0) (2026-12-21)

### Features

* **gpui-android:** Phase 1 UI shell, ViewModel, and Kotlin Activity/JNI bridge ([#100](https://github.com/Seduce0068/openrustbooks/issues/100)) ([ab1a47d](https://github.com/Seduce0068/openrustbooks/commit/ab1a47d0c548524c986a5098c78e26dd929af3cd))
* **gpui-android:** Phase 2 web novel import, diff update, and ACTION_SEND share bridge ([#102](https://github.com/Seduce0068/openrustbooks/issues/102)) ([09c32ca](https://github.com/Seduce0068/openrustbooks/commit/09c32ca6f566c1a1d7abf4e08ba0e0557419f3f0))
* **gpui-android:** Phase 3 bookmarks, reading history, and TTS JNI bridge ([#103](https://github.com/Seduce0068/openrustbooks/issues/103)) ([d598436](https://github.com/Seduce0068/openrustbooks/commit/d59843659223a33788b70e1551d4a45d5b1c0046))

### Bug Fixes

* **gpui-android:** AGP 9 build, UI thread safety, persistence, and share fixes ([#105](https://github.com/Seduce0068/openrustbooks/issues/105)) ([fcc63ef](https://github.com/Seduce0068/openrustbooks/commit/fcc63ef43e4c8712788cd65421b961a1bc50d4a5))
* **gpui-android:** move persistence_path into run closure ([#106](https://github.com/Seduce0068/openrustbooks/issues/106)) ([e8eae37](https://github.com/Seduce0068/openrustbooks/commit/e8eae375a83f1b253e36c6ab016bc317a237a7d9))

## [0.7.0](https://github.com/Seduce0068/openrustbooks/compare/v0.6.2...v0.7.0) (2026-12-20)

### Features

* **mobile:** support Android share intent and PWA share_target URL registration ([#98](https://github.com/Seduce0068/openrustbooks/issues/98)) ([4593a81](https://github.com/Seduce0068/openrustbooks/commit/4593a8143df23dde0806076e0a478701c3a2a4c4))

## [0.6.2](https://github.com/Seduce0068/openrustbooks/compare/v0.6.1...v0.6.2) (2026-12-20)

### Bug Fixes

* **web:** fix adversarial UI clipping, landscape layout, and vertical scroll ([#95](https://github.com/Seduce0068/openrustbooks/issues/95)) ([3c0e2bc](https://github.com/Seduce0068/openrustbooks/commit/3c0e2bcab428b1effd5abc554a4def3e69e5aaab))

## [0.6.1](https://github.com/Seduce0068/openrustbooks/compare/v0.6.0...v0.6.1) (2026-12-20)

### Bug Fixes

* **web:** fix mobile drawer nav visibility and compact bookshelf controls ([#94](https://github.com/Seduce0068/openrustbooks/issues/94)) ([b96ca68](https://github.com/Seduce0068/openrustbooks/commit/b96ca687ddf07f4f1f96f9257d08fa0a0ddc1795))
* **web:** improve mobile reader, bookshelf-first home, and HTML body extraction ([#92](https://github.com/Seduce0068/openrustbooks/issues/92)) ([998f43c](https://github.com/Seduce0068/openrustbooks/commit/998f43c93300a5810a1990304a904d7c11b0c168))

## [0.6.0](https://github.com/Seduce0068/openrustbooks/compare/v0.5.0...v0.6.0) (2026-12-20)

### Features

* **gpui-android:** add M2 bookshelf reader state and mobile host scaffold ([#84](https://github.com/Seduce0068/openrustbooks/issues/84)) ([3fc79a8](https://github.com/Seduce0068/openrustbooks/commit/3fc79a8a6b16795e36cf3f5d42d397efcc8ae2ea))
* **gpui-android:** add M3 persistence, search, theme, and mobile boundaries ([#87](https://github.com/Seduce0068/openrustbooks/issues/87)) ([9bbed6c](https://github.com/Seduce0068/openrustbooks/commit/9bbed6ca6bd7a5d39950a107d86cbd6c8d16694a))
* **gpui-android:** add M4 manual APK verification workflow and parallel distribution decision ([#88](https://github.com/Seduce0068/openrustbooks/issues/88)) ([26ec5e6](https://github.com/Seduce0068/openrustbooks/commit/26ec5e687fc67abbf36efc6d7e3df8f21c5d1d5b))
* **gpui-android:** add prerelease APK workflow for Obtainium ([#91](https://github.com/Seduce0068/openrustbooks/issues/91)) ([b1f0dc1](https://github.com/Seduce0068/openrustbooks/commit/b1f0dc18cb5ca4708e6a47da38e9359f4663556c))

### Bug Fixes

* **android:** complete dogfooding batch 2 and mobile CDP gate ([#90](https://github.com/Seduce0068/openrustbooks/issues/90)) ([1bb66bd](https://github.com/Seduce0068/openrustbooks/commit/1bb66bdb2f82fcf337762c6ee3b5889b6a2bda78))
* **android:** resolve Batch 1 reader, parser, home, and bookshelf UX bugs ([#89](https://github.com/Seduce0068/openrustbooks/issues/89)) ([8d382e2](https://github.com/Seduce0068/openrustbooks/commit/8d382e2fbabff3e82ff8846502c0da6446d5a19f))
* **core:** move futures/bytes to native-only deps and drop unused workspace uuid ([#85](https://github.com/Seduce0068/openrustbooks/issues/85)) ([b4ceeff](https://github.com/Seduce0068/openrustbooks/commit/b4ceeff1164466942e38899cb162f517e5187967))

## [0.5.0](https://github.com/Seduce0068/openrustbooks/compare/v0.4.2...v0.5.0) (2026-12-20)

### Features

* add batch and scheduled novel fetch and manual app update check ([#83](https://github.com/Seduce0068/openrustbooks/issues/83)) ([62d029f](https://github.com/Seduce0068/openrustbooks/commit/62d029f7cae7f606847bc9e5ed280434980ab446))
* **gpui-android:** add M1 independent workspace scaffold and CI ([#81](https://github.com/Seduce0068/openrustbooks/issues/81)) ([6977523](https://github.com/Seduce0068/openrustbooks/commit/697752327fb29bc6970410f8b6f6aa12fc8566c8))

## [0.4.2](https://github.com/Seduce0068/openrustbooks/compare/v0.4.1...v0.4.2) (2026-12-20)

### Bug Fixes

* **web,core:** resolve dogfood batch 1 integrity and UX issues ([#77](https://github.com/Seduce0068/openrustbooks/issues/77)) ([25aba58](https://github.com/Seduce0068/openrustbooks/commit/25aba588febf990798cfb636dfbb5d7dd1267909))
* **web:** dogfood batch 2 accessibility and UX improvements (H5/M6/M3/M4/M5/L1) ([#79](https://github.com/Seduce0068/openrustbooks/issues/79)) ([66e1981](https://github.com/Seduce0068/openrustbooks/commit/66e19817d1c93d28560c22c60a154738a7f0bb5d))
* **web:** persist EPUB in IndexedDB and add chunked backup import progress (H3/H1) ([#80](https://github.com/Seduce0068/openrustbooks/issues/80)) ([8fd041f](https://github.com/Seduce0068/openrustbooks/commit/8fd041fde5c99dbce912e382ccc1f58ded8a1306))

## [0.4.1](https://github.com/Seduce0068/openrustbooks/compare/v0.4.0...v0.4.1) (2026-12-19)

### Bug Fixes

* support WebNovelReader backup ZIP layout and Android bottom insets ([#75](https://github.com/Seduce0068/openrustbooks/issues/75)) ([2495cb2](https://github.com/Seduce0068/openrustbooks/commit/2495cb20d7c37c0e7aca4ba76bf5165f40bfe517))

## [0.4.0](https://github.com/Seduce0068/openrustbooks/compare/v0.3.0...v0.4.0) (2026-12-19)

### Features

* **core,web:** make WebNovelReader backup import size limit configurable ([#73](https://github.com/Seduce0068/openrustbooks/issues/73)) ([4c197fd](https://github.com/Seduce0068/openrustbooks/commit/4c197fd2f530e485eb1c95dadbd63b15c54ef4c4))

## [0.3.0](https://github.com/Seduce0068/openrustbooks/compare/v0.2.0...v0.3.0) (2026-12-19)

### Features

* **ai,settings:** add multi-provider AI support and clarify telemetry/update notices ([#65](https://github.com/Seduce0068/openrustbooks/issues/65)) ([65ef3f5](https://github.com/Seduce0068/openrustbooks/commit/65ef3f5f9f41b4cc6d65c4bafa18bf268b79b4be))
* **core,desktop,web:** add web novel URL fetch, polite rate-limited EPUB3 generation, and update checks ([#69](https://github.com/Seduce0068/openrustbooks/issues/69)) ([58d693d](https://github.com/Seduce0068/openrustbooks/commit/58d693d6ff7bbddc71e947ae32eff2080b24ef15))
* **web,core:** add bookshelf library, WebNovelReader backup import, and UI modernization ([#68](https://github.com/Seduce0068/openrustbooks/issues/68)) ([47db8b1](https://github.com/Seduce0068/openrustbooks/commit/47db8b16c69a2c1c8408a8988efc35444ab12590))

### Bug Fixes

* **core,web:** bound front-matter/XML depth, saturate scroll math, and stabilize position sort ([#57](https://github.com/Seduce0068/openrustbooks/issues/57)) ([9fa864c](https://github.com/Seduce0068/openrustbooks/commit/9fa864ce5bb2a953a301773a6e349ab0c38b4faf))
* **core,web:** bound inline_diff CPU/allocations and harden reader search to O(N+M) ([#55](https://github.com/Seduce0068/openrustbooks/issues/55)) ([f686df9](https://github.com/Seduce0068/openrustbooks/commit/f686df92535b5365a2f1805ee696decd94ded203))
* **core,web:** harden fail-closed input bounds and SW cache writes ([#51](https://github.com/Seduce0068/openrustbooks/issues/51)) ([d322d25](https://github.com/Seduce0068/openrustbooks/commit/d322d25394c39e02930190d97474a138f2c7f077))
* **core,web:** harden prompt loading, web-novel EPUB3 bounds, and page jump handler ([#52](https://github.com/Seduce0068/openrustbooks/issues/52)) ([3b40199](https://github.com/Seduce0068/openrustbooks/commit/3b40199d40aef1c9417fb6dfc5be158db86c1083))
* **core:** harden tag-depth scan linearity, lint determinism, and nav attr parsing ([#54](https://github.com/Seduce0068/openrustbooks/issues/54)) ([1a8778d](https://github.com/Seduce0068/openrustbooks/commit/1a8778da095f0bf96f7283b4dbfcae740edcf007))
* **desktop,core:** harden FS safety, URL/EPUB/IPC validation, and determinism ([#53](https://github.com/Seduce0068/openrustbooks/issues/53)) ([5150a54](https://github.com/Seduce0068/openrustbooks/commit/5150a5458a2d2cb694fa7000ad00acbe995ab18c))
* **desktop,gpui:** harden symlink root boundaries and EPUB reader pre-open checks ([#61](https://github.com/Seduce0068/openrustbooks/issues/61)) ([48fc5f8](https://github.com/Seduce0068/openrustbooks/commit/48fc5f839247239e2c37a8a56ec1ff789e46cdab))
* **gpui,desktop:** harden settings IO, TOC lookup/bounds, and AI input handling ([#60](https://github.com/Seduce0068/openrustbooks/issues/60)) ([45733b6](https://github.com/Seduce0068/openrustbooks/commit/45733b6a448df1cb5fa67c5b6095db81fe36783d))
* **gpui:** refresh Cargo.lock for openrustbooks-core 0.2.0 ([#64](https://github.com/Seduce0068/openrustbooks/issues/64)) ([fa98ce0](https://github.com/Seduce0068/openrustbooks/commit/fa98ce00711db4f0e48d24006ec4aa502acd4bb7))
* **hardening:** fail-closed EPUB fallback and bound web history/counter ops ([#58](https://github.com/Seduce0068/openrustbooks/issues/58)) ([6865c9e](https://github.com/Seduce0068/openrustbooks/commit/6865c9e5367cf43d7555f0042ba3f8faf9b13e9e))
* **web:** harden fragment scroll math, img src bounds, and reader arithmetic ([#59](https://github.com/Seduce0068/openrustbooks/issues/59)) ([bb350d5](https://github.com/Seduce0068/openrustbooks/commit/bb350d5a84c6838138187f36d3161f7bec1b179d))
