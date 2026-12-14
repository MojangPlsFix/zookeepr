#!/usr/bin/env bash
# Downloads the spike fonts from their upstream releases into fonts/ and verifies SHA-256.
# The font files are not committed (M0.B9 owns licence clearance and assets/fonts/).
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p fonts
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fetch() { # url sha256
  local file=$tmp/$(basename "$1")
  curl -fsSL "$1" -o "$file"
  echo "$2  $file" | sha256sum -c --quiet
  echo "$file"
}

geist=$(fetch https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip \
  d1d0044f445342e257e83689207d38c0ebb027906b37f353d31ffb773af13232)
jbm=$(fetch https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip \
  6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf)
nf=$(fetch https://github.com/ryanoasis/nerd-fonts/releases/download/v3.5.1/NerdFontsSymbolsOnly.zip \
  fdca3682534f6f65e1ccb2345b0362ccf67d9b8eca7c8025330946e93e2473bc)

unzip -o -j -q "$geist" geist-font/Geist/ttf/Geist-Regular.ttf geist-font/Geist/ttf/Geist-Medium.ttf \
  geist-font/Geist/ttf/Geist-SemiBold.ttf -d fonts
unzip -o -j -q "$jbm" fonts/ttf/JetBrainsMono-Regular.ttf fonts/ttf/JetBrainsMono-Italic.ttf -d fonts
unzip -o -j -q "$nf" SymbolsNerdFontMono-Regular.ttf -d fonts

sha256sum -c --quiet <<'EOF'
bcfc822b25d278866568521de92385dc99b40bd2c3e99db954683d54bf600e70  fonts/Geist-Regular.ttf
a611cc6c46d5d4276a0a48eaa74515770ef05370ed532110a3e555e1840fdc05  fonts/Geist-Medium.ttf
a79334bea16e53922ead1025dc56417df7a01870f07727189f85c57a7ecd8fd1  fonts/Geist-SemiBold.ttf
a0bf60ef0f83c5ed4d7a75d45838548b1f6873372dfac88f71804491898d138f  fonts/JetBrainsMono-Regular.ttf
9d0a1f7a708e6af183f1193b7e81d40da294f5c67682c085d8401c60aac8ded4  fonts/JetBrainsMono-Italic.ttf
fe471e538392f51910faab985fa8e192a39dd3426125edd15b71b3680df0e749  fonts/SymbolsNerdFontMono-Regular.ttf
EOF
echo "fonts ok"
