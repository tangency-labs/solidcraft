#!/usr/bin/env bash
# Moves the apt repository's indexes between a local directory and its R2 bucket (S3 API).
# Used by .github/workflows/apt.yml around packaging/linux/apt-repo.sh.
#
#   packaging/linux/apt-sync.sh fetch  <repo-dir> <suite>   current indexes of a suite
#   packaging/linux/apt-sync.sh upload <repo-dir> <suite>   a rebuilt suite, InRelease last
#   packaging/linux/apt-sync.sh put    <file> <key> <content-type>
#
# Environment: R2_ENDPOINT (https://<account>.r2.cloudflarestorage.com), R2_BUCKET,
# R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY.
#
# fetch refuses to treat an error as an empty suite: a suite with a Release must deliver every
# Packages file, or the run stops before anything is uploaded, so a failed read never drops
# earlier versions from the index.
set -euo pipefail

: "${R2_ENDPOINT:?}" "${R2_BUCKET:?}" "${R2_ACCESS_KEY_ID:?}" "${R2_SECRET_ACCESS_KEY:?}"
ARCHES="amd64 arm64"

s3() { # s3 <curl args...>: a signed request to the bucket
  curl -sS --retry 5 --retry-all-errors --retry-delay 3 \
    --aws-sigv4 "aws:amz:auto:s3" --user "$R2_ACCESS_KEY_ID:$R2_SECRET_ACCESS_KEY" "$@"
}

get() { # get <key> <file>: prints the HTTP status; the body goes to <file>
  s3 -H "x-amz-content-sha256: $(printf '' | sha256sum | cut -d' ' -f1)" \
    -o "$2" -w '%{http_code}' "$R2_ENDPOINT/$R2_BUCKET/$1"
}

put() { # put <file> <key> <content-type> [cache-control]
  local code
  code="$(s3 -X PUT --data-binary "@$1" \
    -H "x-amz-content-sha256: $(sha256sum "$1" | cut -d' ' -f1)" \
    -H "Content-Type: $3" -H "Cache-Control: ${4:-no-cache}" \
    -o /dev/null -w '%{http_code}' "$R2_ENDPOINT/$R2_BUCKET/$2")"
  if [ "$code" != 200 ]; then
    echo "error: PUT $2 answered $code" >&2
    exit 1
  fi
  echo "uploaded $2"
}

fetch() {
  local repo="$1" suite="$2" code arch dir
  mkdir -p "$repo/dists/$suite"
  code="$(get "dists/$suite/Release" "$repo/dists/$suite/Release.old")"
  rm -f "$repo/dists/$suite/Release.old"
  case "$code" in
    404) echo "dists/$suite is new"; return 0 ;;
    200) ;;
    *) echo "error: GET dists/$suite/Release answered $code" >&2; exit 1 ;;
  esac
  for arch in $ARCHES; do
    dir="$repo/dists/$suite/main/binary-$arch"
    mkdir -p "$dir"
    code="$(get "dists/$suite/main/binary-$arch/Packages" "$dir/Packages")"
    if [ "$code" != 200 ]; then
      echo "error: GET dists/$suite/main/binary-$arch/Packages answered $code" >&2
      exit 1
    fi
    echo "dists/$suite/$arch: $(grep -c '^Package: ' "$dir/Packages" || true) package versions"
  done
}

upload() {
  local repo="$1" suite="$2" f key type
  cd "$repo"
  # Content first (by-hash copies are immutable), then the indexes, then the signed Release.
  for f in $(find "dists/$suite" -path '*/by-hash/*' -type f | sort); do
    put "$f" "$f" application/octet-stream "public, max-age=31536000, immutable"
  done
  for f in $(find "dists/$suite" -name 'Packages*' -type f | sort); do
    case "$f" in *.gz) type=application/gzip ;; *) type=text/plain ;; esac
    put "$f" "$f" "$type"
  done
  for key in Release Release.gpg InRelease; do
    put "dists/$suite/$key" "dists/$suite/$key" text/plain
  done
}

case "${1:-}" in
  fetch) fetch "$2" "$3" ;;
  upload) upload "$2" "$3" ;;
  put) put "$2" "$3" "$4" ;;
  *) echo "usage: $0 fetch|upload <repo-dir> <suite> | put <file> <key> <content-type>" >&2; exit 2 ;;
esac
