# Third-party notices

## VitaDeploy package-head template

`crates/vitdirstat-core/src/headbin.rs` contains the package-head template distributed by
[SKGleba/VitaDeploy](https://github.com/SKGleba/VitaDeploy). The code that fills it is a
Rust port of `prepare_package_head` in VitaCompanion (MIT, (c) 2019 devnoname120).

The MIT License (MIT)

Copyright (c) 2021 skgleba

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## rars

`vendor/rars` is [rars](https://github.com/bitplane/rars) 0.13.1 under the Apache License 2.0,
with the changes listed in `vendor/rars/VITDIRSTAT.md`. Its licence is `vendor/rars/COPYING`.

## ring

The TLS code uses [ring](https://github.com/briansmith/ring) 0.17.14 from the
[vita-rust fork](https://github.com/vita-rust/ring/tree/v0.17.14-vita), which adds the Vita.
It's under the Apache License 2.0 and the ISC License, and its BoringSSL parts keep their
own notices in that repository's `LICENSE` files.

## webpki-roots

The root certificates are Mozilla's, from [webpki-roots](https://github.com/rustls/webpki-roots)
1.0.12 under the [Community Data License Agreement, Permissive, version 2.0](https://cdla.dev/permissive-2-0/).
