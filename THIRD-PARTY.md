# Third-party code, models and images

`tools/third_party.py` writes this file; the parts that are not libraries are listed in that script.

## Data and pictures

| What | Where from | Licence |
|---|---|---|
| Weights of common empty reels (`crates/core/src/stock.rs`) | [SpoolmanDB](https://github.com/Donkie/SpoolmanDB), Copyright (c) 2024 Donkie, and ELEGOO's product pages | MIT; the product pages were read for facts |
| List of published firmware, read at run time | [cc2-firmwares](https://github.com/suchmememanyskill/cc2-firmwares) | nothing of it is part of this repository |
| App icon (`app/icons.mjs`), pixel printer, simulated camera pictures (`crates/recorder/tests/sim/cam*.jpg`) | drawn for this project by its own scripts | same as this project |
| Pictures in the README (`docs/pictures`) | the app itself with simulated printers and made-up files | same as this project |
| Certificates of Bambu Lab's signing authority (`crates/recorder/certs/bambu_lab.pem`), to recognise its printers | published by Bambu Lab for its own programs | facts, unchanged |
| 3D models | none: the tests make their own simple shapes | |
| Fonts | none: the app uses the fonts of the system | |

## Read for facts, no code copied

| Project | Licence |
|---|---|
| [elegoo-homeassistant](https://github.com/danielcherubini/elegoo-homeassistant) | MIT |
| [elegoo-link](https://github.com/ELEGOO-3D/elegoo-link) | Apache-2.0 |
| [Klipper](https://github.com/Klipper3d/klipper), [Moonraker](https://github.com/Arksine/moonraker) | GPL-3.0 |
| [OctoPrint](https://github.com/OctoPrint/OctoPrint) | AGPL-3.0 |
| [PrusaLink's interface description](https://github.com/prusa3d/Prusa-Link-Web), [Prusa-Firmware-Buddy](https://github.com/prusa3d/Prusa-Firmware-Buddy) | AGPL-3.0, GPL-3.0 |
| [OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI) | no licence file found |

## Libraries in the app (Rust)

| Library | Licence | Source |
|---|---|---|
| adler2 v2.0.1 | 0BSD OR MIT OR Apache-2.0 | https://github.com/oyvindln/adler2 |
| aho-corasick v1.1.5 | Unlicense OR MIT | https://github.com/BurntSushi/aho-corasick |
| alloc-no-stdlib v3.0.0 | BSD-3-Clause | https://github.com/dropbox/rust-alloc-no-stdlib |
| alloc-stdlib v0.3.0 | BSD-3-Clause | https://github.com/dropbox/rust-alloc-no-stdlib |
| anyhow v1.0.105 | MIT OR Apache-2.0 | https://github.com/dtolnay/anyhow |
| atomic-waker v1.1.2 | Apache-2.0 OR MIT | https://github.com/smol-rs/atomic-waker |
| auto-launch v0.6.1 | MIT | https://github.com/zzzgydi/auto-launch.git |
| base64 v0.22.1 | MIT OR Apache-2.0 | https://github.com/marshallpierce/rust-base64 |
| base64 v0.23.1 | MIT OR Apache-2.0 | https://github.com/marshallpierce/rust-base64 |
| bit-set v0.11.1 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-vec |
| bit-vec v0.10.2 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-vec |
| bitflags v1.3.2 | MIT/Apache-2.0 | https://github.com/bitflags/bitflags |
| bitflags v2.13.3 | MIT OR Apache-2.0 | https://github.com/bitflags/bitflags |
| block-buffer v0.12.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| brotli v9.1.6 | BSD-3-Clause AND MIT | https://github.com/dropbox/rust-brotli |
| brotli-decompressor v6.4.2 | BSD-3-Clause/MIT | https://github.com/dropbox/rust-brotli-decompressor |
| bumpalo v3.20.4 | MIT OR Apache-2.0 | https://github.com/fitzgen/bumpalo |
| byteorder v1.5.1 | Unlicense OR MIT | https://github.com/BurntSushi/byteorder |
| bytes v1.12.2 | MIT | https://github.com/tokio-rs/bytes |
| camino v1.2.6 | MIT OR Apache-2.0 | https://github.com/camino-rs/camino |
| cargo-platform v0.3.5 | MIT OR Apache-2.0 | https://github.com/rust-lang/cargo |
| cargo_metadata v0.23.1 | MIT | https://github.com/oli-obk/cargo_metadata |
| cfb v0.14.0 | MIT | https://github.com/mdsteele/rust-cfb |
| cfg-if v1.0.5 | MIT OR Apache-2.0 | https://github.com/rust-lang/cfg-if |
| chacha20 v0.10.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/stream-ciphers |
| chrono v0.4.46 | MIT OR Apache-2.0 | https://github.com/chronotope/chrono |
| const-oid v0.10.3 | Apache-2.0 OR MIT | https://github.com/RustCrypto/formats |
| constant_time_eq v0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | https://codeberg.org/cesarb/constant_time_eq |
| cookie v0.18.4 | MIT OR Apache-2.0 | https://github.com/SergioBenitez/cookie-rs |
| cpufeatures v0.3.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| crc32fast v1.5.6 | MIT OR Apache-2.0 | https://github.com/srijs/rust-crc32fast |
| crossbeam-channel v0.5.17 | MIT OR Apache-2.0 | https://github.com/crossbeam-rs/crossbeam |
| crossbeam-utils v0.8.23 | MIT OR Apache-2.0 | https://github.com/crossbeam-rs/crossbeam |
| crypto-common v0.2.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/traits |
| cssparser v0.38.0 | MPL-2.0 | https://github.com/servo/rust-cssparser |
| cssparser-macros v0.7.1 | MPL-2.0 | https://github.com/servo/rust-cssparser |
| ctor v1.0.15 | Apache-2.0 OR MIT | https://github.com/mmastrac/linktime |
| darling v0.24.1 | MIT | https://github.com/TedDriggs/darling |
| darling_core v0.24.1 | MIT | https://github.com/TedDriggs/darling |
| darling_macro v0.24.1 | MIT | https://github.com/TedDriggs/darling |
| deranged v0.5.9 | MIT OR Apache-2.0 | https://github.com/jhpratt/deranged |
| derive_more v2.1.1 | MIT | https://github.com/JelteF/derive_more |
| derive_more-impl v2.1.1 | MIT | https://github.com/JelteF/derive_more |
| digest v0.11.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/traits |
| dirs v6.0.0 | MIT OR Apache-2.0 | https://github.com/soc/dirs-rs |
| dirs v7.0.0 | MIT OR Apache-2.0 | https://codeberg.org/dirs/dirs-rs |
| dirs-sys v0.5.0 | MIT OR Apache-2.0 | https://github.com/dirs-dev/dirs-sys-rs |
| displaydoc v0.2.7 | MIT OR Apache-2.0 | https://github.com/yaahc/displaydoc |
| dom_query v0.30.1 | MIT | https://github.com/niklak/dom_query |
| dpi v0.1.2 | Apache-2.0 AND MIT | https://github.com/rust-windowing/winit |
| dtoa v1.0.11 | MIT OR Apache-2.0 | https://github.com/dtolnay/dtoa |
| dtoa-short v0.3.5 | MPL-2.0 | https://github.com/upsuper/dtoa-short |
| dunce v1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | https://gitlab.com/kornelski/dunce |
| dyn-clone v1.0.20 | MIT OR Apache-2.0 | https://github.com/dtolnay/dyn-clone |
| equivalent v1.0.3 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/equivalent |
| erased-serde v0.4.12 | MIT OR Apache-2.0 | https://github.com/dtolnay/erased-serde |
| fallible-iterator v0.3.0 | MIT/Apache-2.0 | https://github.com/sfackler/rust-fallible-iterator |
| fallible-streaming-iterator v0.1.9 | MIT/Apache-2.0 | https://github.com/sfackler/fallible-streaming-iterator |
| fastrand v2.5.0 | Apache-2.0 OR MIT | https://github.com/smol-rs/fastrand |
| fdeflate v0.3.7 | MIT OR Apache-2.0 | https://github.com/image-rs/fdeflate |
| flate2 v1.2.0 | MIT OR Apache-2.0 | https://github.com/rust-lang/flate2-rs |
| flume v0.11.1 | Apache-2.0/MIT | https://github.com/zesterer/flume |
| fnv v1.0.7 | Apache-2.0 / MIT | https://github.com/servo/rust-fnv |
| foldhash v0.2.0 | Zlib | https://github.com/orlp/foldhash |
| form_urlencoded v1.2.3 | MIT OR Apache-2.0 | https://github.com/servo/rust-url |
| futures-channel v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-core v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-macro v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-sink v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-task v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-util v0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| getrandom v0.2.17 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| getrandom v0.3.4 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| getrandom v0.4.4 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| glob v0.3.4 | MIT OR Apache-2.0 | https://github.com/rust-lang/glob |
| hashbrown v0.12.3 | MIT OR Apache-2.0 | https://github.com/rust-lang/hashbrown |
| hashbrown v0.17.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/hashbrown |
| hashlink v0.12.3 | MIT OR Apache-2.0 | https://github.com/djc/hashlink |
| heck v0.5.0 | MIT OR Apache-2.0 | https://github.com/withoutboats/heck |
| html5ever v0.40.1 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| http v1.6.0 | MIT OR Apache-2.0 | https://github.com/hyperium/http |
| http-body v1.1.0 | MIT | https://github.com/hyperium/http-body |
| http-body-util v0.1.5 | MIT | https://github.com/hyperium/http-body |
| httparse v1.10.1 | MIT OR Apache-2.0 | https://github.com/seanmonstar/httparse |
| hybrid-array v0.4.16 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hybrid-array |
| hyper v1.13.1 | MIT | https://github.com/hyperium/hyper |
| hyper-tls v0.6.0 | MIT/Apache-2.0 | https://github.com/hyperium/hyper-tls |
| hyper-util v0.1.23 | MIT | https://github.com/hyperium/hyper-util |
| ico v0.6.0 | MIT | https://github.com/mdsteele/rust-ico |
| icu_collections v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_locale_core v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_normalizer v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_normalizer_data v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_properties v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_properties_data v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_provider v2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| ident_case v1.0.1 | MIT/Apache-2.0 | https://github.com/TedDriggs/ident_case |
| idna v1.1.0 | MIT OR Apache-2.0 | https://github.com/servo/rust-url/ |
| idna_adapter v1.2.2 | Apache-2.0 OR MIT | https://github.com/hsivonen/idna_adapter |
| if-addrs v0.13.4 | MIT OR BSD-3-Clause | https://github.com/messense/if-addrs |
| indexmap v1.9.3 | Apache-2.0 OR MIT | https://github.com/bluss/indexmap |
| indexmap v2.15.0 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/indexmap |
| infer v0.22.0 | MIT | https://github.com/bojand/infer |
| ipnet v2.12.3 | MIT OR Apache-2.0 | https://github.com/krisprice/ipnet |
| itoa v1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| json-patch v5.0.0 | MIT/Apache-2.0 | https://github.com/idubrov/json-patch |
| jsonptr v0.8.2 | MIT OR Apache-2.0 | https://github.com/chanced/jsonptr |
| keyboard-types v0.8.3 | MIT OR Apache-2.0 | https://github.com/rust-windowing/keyboard-types |
| keyring v3.6.3 | MIT OR Apache-2.0 | https://github.com/hwchen/keyring-rs.git |
| libc v0.2.192 | MIT OR Apache-2.0 | https://github.com/rust-lang/libc |
| libsqlite3-sys v0.41.0 | MIT | https://github.com/rusqlite/rusqlite |
| litemap v0.8.3 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| lock_api v0.4.14 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| log v0.4.35 | MIT OR Apache-2.0 | https://github.com/rust-lang/log |
| markup5ever v0.40.0 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| md5 v0.8.1 | Apache-2.0 OR MIT | https://github.com/stainless-steel/md5 |
| memchr v2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| mime v0.3.18 | MIT OR Apache-2.0 | https://github.com/hyperium/mime |
| minisign-verify v0.3.2 | MIT | https://github.com/jedisct1/rust-minisign-verify |
| miniz_oxide v0.8.9 | MIT OR Zlib OR Apache-2.0 | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| miniz_oxide v0.9.1 | MIT OR Zlib OR Apache-2.0 | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| mio v1.2.6 | MIT | https://github.com/tokio-rs/mio |
| muda v0.22.3 | Apache-2.0 OR MIT | https://github.com/tauri-apps/muda |
| native-tls v0.2.18 | MIT OR Apache-2.0 | https://github.com/rust-native-tls/rust-native-tls |
| new_debug_unreachable v1.0.6 | MIT | https://github.com/mbrubeck/rust-debug-unreachable |
| notify v9.0.1 | CC0-1.0 | https://github.com/notify-rs/notify.git |
| notify-rust v4.19.1 | MIT OR Apache-2.0 | https://github.com/hoodie/notify-rust |
| notify-types v2.3.1 | MIT OR Apache-2.0 | https://github.com/notify-rs/notify.git |
| num-conv v0.2.2 | MIT OR Apache-2.0 | https://github.com/jhpratt/num-conv |
| num-traits v0.2.19 | MIT OR Apache-2.0 | https://github.com/rust-num/num-traits |
| once_cell v1.21.4 | MIT OR Apache-2.0 | https://github.com/matklad/once_cell |
| open v5.4.5 | MIT | https://github.com/Byron/open-rs |
| option-ext v0.2.0 | MPL-2.0 | https://github.com/soc/option-ext.git |
| parking_lot v0.12.5 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| parking_lot_core v0.9.12 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| percent-encoding v2.3.2 | MIT OR Apache-2.0 | https://github.com/servo/rust-url/ |
| phf v0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_generator v0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_macros v0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_shared v0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| pin-project-lite v0.2.19 | Apache-2.0 OR MIT | https://github.com/taiki-e/pin-project-lite |
| plist v1.11.1 | MIT | https://github.com/ebarnard/rust-plist/ |
| png v0.17.16 | MIT OR Apache-2.0 | https://github.com/image-rs/image-png |
| png v0.18.1 | MIT OR Apache-2.0 | https://github.com/image-rs/image-png |
| potential_utf v0.1.6 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| powerfmt v0.2.1 | MIT OR Apache-2.0 | https://github.com/jhpratt/powerfmt |
| precomputed-hash v0.1.1 | MIT | https://github.com/emilio/precomputed-hash |
| proc-macro2 v1.0.113 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 |
| quick-xml v0.43.0 | MIT | https://github.com/tafia/quick-xml |
| quote v1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote |
| rand v0.10.5 | MIT OR Apache-2.0 | https://github.com/rust-random/rand |
| rand_core v0.10.1 | MIT OR Apache-2.0 | https://github.com/rust-random/rand_core |
| raw-window-handle v0.6.2 | MIT OR Apache-2.0 OR Zlib | https://github.com/rust-windowing/raw-window-handle |
| regex v1.13.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| regex-automata v0.4.19 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| regex-syntax v0.8.12 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| reqwest v0.13.6 | MIT OR Apache-2.0 | https://github.com/seanmonstar/reqwest |
| rfd v0.18.0 | MIT | https://github.com/PolyMeilex/rfd |
| ring v0.17.14 | Apache-2.0 AND ISC | https://github.com/briansmith/ring |
| rumqttc v0.24.0 | Apache-2.0 | https://github.com/bytebeamio/rumqtt |
| rusqlite v0.44.0 | MIT | https://github.com/rusqlite/rusqlite |
| rustc-hash v2.1.5 | Apache-2.0 OR MIT | https://github.com/rust-lang/rustc-hash |
| rustls v0.23.49 | Apache-2.0 OR ISC OR MIT | https://github.com/rustls/rustls |
| rustls-pki-types v1.16.0 | MIT OR Apache-2.0 | https://github.com/rustls/pki-types |
| rustls-webpki v0.103.17 | ISC | https://github.com/rustls/webpki |
| same-file v1.0.6 | Unlicense/MIT | https://github.com/BurntSushi/same-file |
| schannel v0.1.31 | MIT | https://github.com/steffengy/schannel-rs |
| schemars v0.8.22 | MIT | https://github.com/GREsau/schemars |
| schemars_derive v0.8.22 | MIT | https://github.com/GREsau/schemars |
| scopeguard v1.2.0 | MIT OR Apache-2.0 | https://github.com/bluss/scopeguard |
| selectors v0.41.0 | MPL-2.0 | https://github.com/servo/stylo |
| semver v1.0.28 | MIT OR Apache-2.0 | https://github.com/dtolnay/semver |
| serde v1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde-untagged v0.1.9 | MIT OR Apache-2.0 | https://github.com/dtolnay/serde-untagged |
| serde_core v1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_derive v1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_derive_internals v0.29.1 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json v1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| serde_repr v0.1.21 | MIT OR Apache-2.0 | https://github.com/dtolnay/serde-repr |
| serde_spanned v1.1.3 | MIT OR Apache-2.0 | https://github.com/toml-rs/toml |
| serde_with v3.25.0 | MIT OR Apache-2.0 | https://github.com/jonasbb/serde_with/ |
| serde_with_macros v3.25.0 | MIT OR Apache-2.0 | https://github.com/jonasbb/serde_with/ |
| serialize-to-javascript v0.1.2 | MIT OR Apache-2.0 | https://github.com/chippers/serialize-to-javascript |
| serialize-to-javascript-impl v0.1.2 | MIT OR Apache-2.0 | https://github.com/chippers/serialize-to-javascript |
| servo_arc v0.5.0 | MIT OR Apache-2.0 | https://github.com/servo/stylo |
| sha2 v0.11.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| simd-adler32 v0.3.10 | MIT | https://github.com/mcountryman/simd-adler32 |
| siphasher v1.0.6 | MIT OR Apache-2.0 | https://github.com/jedisct1/rust-siphash |
| slab v0.4.12 | MIT | https://github.com/tokio-rs/slab |
| smallvec v1.16.7 | MIT OR Apache-2.0 | https://github.com/smallvec/smallvec |
| socket2 v0.6.7 | MIT OR Apache-2.0 | https://github.com/rust-lang/socket2 |
| spin v0.9.9 | MIT | https://github.com/mvdnes/spin-rs.git |
| stable_deref_trait v1.2.1 | MIT OR Apache-2.0 | https://github.com/storyyeller/stable_deref_trait |
| string_cache v0.11.0 | MIT OR Apache-2.0 | https://github.com/servo/string-cache |
| strsim v0.11.1 | MIT | https://github.com/rapidfuzz/strsim-rs |
| subtle v2.6.1 | BSD-3-Clause | https://github.com/dalek-cryptography/subtle |
| syn v2.0.119 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| syn v3.0.12 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| sync_wrapper v1.0.3 | Apache-2.0 | https://github.com/Actyx/sync_wrapper |
| synstructure v0.14.0 | MIT | https://github.com/mystor/synstructure |
| tao v0.38.1 | Apache-2.0 | https://github.com/tauri-apps/tao |
| tauri v2.13.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-codegen v2.8.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-macros v2.8.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-plugin-autostart v2.7.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-dialog v2.9.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-fs v2.8.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-notification v2.8.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-opener v2.7.3 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-single-instance v2.5.5 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-plugin-updater v2.14.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/plugins-workspace |
| tauri-runtime v2.13.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-runtime-wry v2.14.0 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-utils v2.11.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri |
| tauri-winrt-notification v0.8.1 | MIT OR Apache-2.0 | https://github.com/tauri-apps/winrt-notification |
| tempfile v3.27.0 | MIT OR Apache-2.0 | https://github.com/Stebalien/tempfile |
| tendril v0.5.1 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| thiserror v1.0.69 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| thiserror v2.0.27 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| thiserror-impl v1.0.69 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| thiserror-impl v2.0.27 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| time v0.3.55 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| time-core v0.1.9 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| time-macros v0.2.32 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| tinystr v0.8.5 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| tokio v1.55.1 | MIT | https://github.com/tokio-rs/tokio |
| tokio-macros v2.7.2 | MIT | https://github.com/tokio-rs/tokio |
| tokio-native-tls v0.3.1 | MIT | https://github.com/tokio-rs/tls |
| tokio-util v0.7.20 | MIT | https://github.com/tokio-rs/tokio |
| toml v1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | https://github.com/toml-rs/toml |
| toml_datetime v1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | https://github.com/toml-rs/toml |
| toml_parser v1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | https://github.com/toml-rs/toml |
| toml_writer v1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | https://github.com/toml-rs/toml |
| tower v0.5.3 | MIT | https://github.com/tower-rs/tower |
| tower-http v0.7.1 | MIT | https://github.com/tower-rs/tower-http |
| tower-layer v0.3.3 | MIT | https://github.com/tower-rs/tower |
| tower-service v0.3.3 | MIT | https://github.com/tower-rs/tower |
| tracing v0.1.45 | MIT | https://github.com/tokio-rs/tracing |
| tracing-attributes v0.1.32 | MIT | https://github.com/tokio-rs/tracing |
| tracing-core v0.1.37 | MIT | https://github.com/tokio-rs/tracing |
| tray-icon v0.27.0 | MIT OR Apache-2.0 | https://github.com/tauri-apps/tray-icon |
| try-lock v0.2.5 | MIT | https://github.com/seanmonstar/try-lock |
| typed-path v0.13.0 | MIT OR Apache-2.0 | https://github.com/chipsenkbeil/typed-path |
| typeid v1.0.3 | MIT OR Apache-2.0 | https://github.com/dtolnay/typeid |
| typenum v1.20.1 | MIT OR Apache-2.0 | https://github.com/paholg/typenum |
| unicode-ident v1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident |
| unicode-segmentation v1.14.0 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-segmentation |
| untrusted v0.9.0 | ISC | https://github.com/briansmith/untrusted |
| url v2.5.9 | MIT OR Apache-2.0 | https://github.com/servo/rust-url |
| urlpattern v0.6.0 | MIT | https://github.com/denoland/rust-urlpattern |
| utf8_iter v1.1.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/utf8_iter |
| utf_types v1.0.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/utf_types |
| uuid v1.30.0 | Apache-2.0 OR MIT | https://github.com/uuid-rs/uuid |
| walkdir v2.5.1 | Unlicense/MIT | https://github.com/BurntSushi/walkdir |
| want v0.3.2 | MIT | https://github.com/seanmonstar/want |
| web-time v1.1.0 | MIT OR Apache-2.0 | https://github.com/daxpedda/web-time |
| web_atoms v0.3.0 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| webview2-com v0.39.1 | MIT | https://github.com/wravery/webview2-rs |
| webview2-com-macros v0.8.1 | MIT | https://github.com/wravery/webview2-rs |
| webview2-com-sys v0.39.1 | MIT | https://github.com/wravery/webview2-rs |
| winapi-util v0.1.11 | Unlicense OR MIT | https://github.com/BurntSushi/winapi-util |
| window-vibrancy v0.8.1 | Apache-2.0 OR MIT | https://github.com/tauri-apps/tauri-plugin-vibrancy |
| windows v0.62.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-collections v0.3.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-core v0.62.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-future v0.3.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-implement v0.60.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-interface v0.59.3 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-link v0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-link v0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-numerics v0.3.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-registry v0.6.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-result v0.4.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-strings v0.5.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys v0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys v0.52.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys v0.59.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys v0.60.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys v0.61.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-targets v0.52.6 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-targets v0.53.5 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-threading v0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-version v0.1.7 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows_x86_64_gnu v0.52.6 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows_x86_64_gnu v0.53.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| winnow v1.0.5 | MIT | https://github.com/winnow-rs/winnow |
| writeable v0.6.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| wry v0.58.3 | Apache-2.0 OR MIT | https://github.com/tauri-apps/wry |
| xxhash-rust v0.8.21 | BSL-1.0 | https://github.com/DoumanAsh/xxhash-rust |
| yoke v0.8.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| yoke-derive v0.8.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerofrom v0.1.8 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerofrom-derive v0.1.8 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zeroize v1.9.2 | Apache-2.0 OR MIT | https://github.com/RustCrypto/utils |
| zeroize_derive v1.5.0 | Apache-2.0 OR MIT | https://github.com/RustCrypto/utils |
| zerotrie v0.2.5 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerovec v0.11.9 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerovec-derive v0.11.7 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zip v9.10.1 | MIT | https://github.com/zip-rs/zip2 |
| zlib-rs v0.6.10 | Zlib | https://github.com/trifectatechfoundation/zlib-rs |
| zmij v1.0.23 | MIT | https://github.com/dtolnay/zmij |
| zopfli v0.8.4 | Apache-2.0 | https://github.com/zopfli-rs/zopfli |

## Libraries in the interface (JavaScript)

| Library | Licence |
|---|---|
| @tauri-apps/api 2.13.0 | Apache-2.0 OR MIT |
| react 19.3.1 | MIT |
| react-dom 19.3.1 | MIT |
| scheduler 0.28.0 | MIT |

Vite, TypeScript, the Tauri command line and Playwright are used to build and test, and are not part of the app.
The installer is made with NSIS (zlib licence) and fetches Microsoft's WebView2 when Windows lacks it.
