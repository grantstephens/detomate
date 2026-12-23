# Detomate plugin, wrapper and separate-module exception

Detomate is licensed under the [GNU Affero General Public License, version 3 only](LICENSE) (AGPL-3.0). This file is an **additional permission under section 7 of that licence**, granted by the copyright holder. It is part of Detomate's licence everywhere the AGPL-3.0 is named: read the two together.

## Definitions

- **Detomate** means this work: the Rust crates, the service, the browser client and everything else in this repository, and any modified version of it.
- **Interface** means any of:
  1. the HTTP protocol of the service, as documented in `docs/contracts/service-protocol.md`;
  2. the configuration file formats and the record (log) format, as documented in `docs/`;
  3. any C interface (foreign-function interface), WebAssembly module interface or other plugin interface that Detomate publishes as such in its documentation;
  4. the browser client files exactly as Detomate serves them, loaded unmodified by a page.
- **Separate Component** means a plugin, WebAssembly module, language wrapper, client library, integration or other program that (a) communicates with Detomate only through the Interface, and (b) contains no part of Detomate's source code, other than interface definitions, headers and example code that Detomate publishes for the purpose of being copied into such components.

## The permission

You may write, license, convey and run Separate Components under any terms you choose, including proprietary terms. The AGPL-3.0 does not require you to license a Separate Component under the AGPL-3.0, or to offer its source to anyone, merely because it talks to Detomate through the Interface. Running an unmodified Detomate next to a Separate Component, and offering both to users over a network, does not make section 13 of the AGPL-3.0 apply to the Separate Component.

## What it does not cover

- Detomate itself, and every modified version of it, stay under the AGPL-3.0 only, including section 13: if you modify Detomate and let other people interact with your version over a network, you must offer them its source.
- Code copied from Detomate (other than the interface definitions, headers and examples mentioned above), or Detomate's crates linked into your program, is part of a modified Detomate and not a Separate Component.
- Nothing here limits what you may already do under the AGPL-3.0.

## Removing it

As section 7 of the AGPL-3.0 allows, when you convey a copy of Detomate or a modified version of it, you may remove this additional permission from your copy or from any part of it.

## Status

This text was written by the project's author and **has not been reviewed by a lawyer**. Whether a given plugin is a separate work is a legal question this file cannot settle for every case. If you depend on it, get your own advice, or ask: hello@hub13.xyz.
