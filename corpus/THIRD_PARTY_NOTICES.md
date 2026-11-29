# Third-party notices

The situations in `situations.json` were chosen by reading the test suites of seven migration tools. The SQL in each
situation was written for this corpus on its own `users` and `orders` schema; a few short cases are close to the
cited test (the four `sqlite-*` situations from Atlas, `drop-column-new-table` from Bytebase). Each situation's
`sources` names the file, line and commit it came from. None of the tools is copyleft.

| Tool | Repository @ commit | Licence (SPDX) | Copyright |
|---|---|---|---|
| Squawk | https://github.com/sbdchd/squawk @ `8051fb703340e94046a8300256360754973bbe59` | Apache-2.0 OR MIT (used under MIT) | Squawk Team & Contributors (from its Cargo.toml; the licence files name no holder) |
| strong_migrations | https://github.com/ankane/strong_migrations @ `33234d02c076a51983826687771d84026de6d2d8` | MIT | Copyright (c) 2013 Bob Remeika and David Waller, 2015-2026 Andrew Kane |
| pg-schema-diff | https://github.com/stripe/pg-schema-diff @ `9ada4710c28718312557c84cca1be4b2557eed54` | MIT | Copyright (c) 2023- Stripe, Inc. (https://stripe.com) |
| Bytebase | https://github.com/bytebase/bytebase @ `af4c564830d411aa19804d730128d80eed6e1c27` | MIT (the cited files) | Copyright (c) 2022-present Bytebase. |
| Atlas | https://github.com/ariga/atlas @ `d1a2358f4eaf26edc62c63bfa01be2875bfe8996` | Apache-2.0 | Ariga (the repository owner; the licence file names no holder) |
| django-migration-linter | https://github.com/3YOURMIND/django-migration-linter @ `0dab899b01b8be329fa1df74a70705fd228bcab0` | Apache-2.0 | 3YOURMIND (the repository owner; the licence file names no holder) |
| eugene | https://github.com/kaaveland/eugene @ `3356eea43f3fa30e2e61d206d5f96c253cd8c6e3` | MIT | Copyright (c) 2024 Robin Kåveland |

Bytebase licenses directories with "enterprise" in their name under its own enterprise licence and the rest under MIT.
Every Bytebase file cited here is under `backend/plugin/advisor/pg/test`.

The Apache License 2.0 text is in `../LICENSE`.

## MIT License

Applies to Squawk, strong_migrations, pg-schema-diff, Bytebase (outside its enterprise directories) and eugene, each
under the copyright line in the table above.

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```
