#!/usr/bin/env bash
# Copyright (c) 2026 Innovation Trigger B.V. All rights reserved.
#
# This software is proprietary. The PDFluent application is free to use,
# including for commercial purposes. Redistribution, or extraction or reuse
# of its components (including the embedded PDF engine), requires a licence.
# See https://pdfluent.com/license for terms.
#
# The system packages a Linux build of PDFluent needs on Ubuntu 24.04 (#1044):
# the WebKitGTK 4.1 and GTK 3 headers Tauri links against, and the tools the
# deb and AppImage bundlers call (patchelf, file, desktop-file-utils). xvfb and
# xauth are for packaging/linux/smoke-appimage.sh on a machine without a display.
# Node and the Rust toolchain are not installed here (rust-toolchain.toml pins
# the latter).
set -euo pipefail

packages=(
  build-essential
  pkg-config
  libssl-dev
  libwebkit2gtk-4.1-dev
  libgtk-3-dev
  librsvg2-dev
  libayatana-appindicator3-dev
  patchelf
  file
  desktop-file-utils
  xvfb
  xauth
)

sudo=""
if [ "$(id -u)" -ne 0 ]; then sudo="sudo"; fi
$sudo apt-get update
DEBIAN_FRONTEND=noninteractive $sudo apt-get install -y --no-install-recommends "${packages[@]}"
