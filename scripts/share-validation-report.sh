#!/usr/bin/env bash
# Upload the BMS data-quality report to s3://ouroflux-shares/ and print the
# customer-facing URL.
#
# The bucket policy grants public s3:GetObject on the bms/ prefix, so the URL
# is permanent (no expiry, no signature). Non-critical catalogue data — fine
# to share openly. Other bucket prefixes remain private.
#
# Usage:
#   ./scripts/share-validation-report.sh             # upload + print URL
#   ./scripts/share-validation-report.sh --url-only  # skip upload
#   ./scripts/share-validation-report.sh --presigned # private link instead

set -euo pipefail

BUCKET=ouroflux-shares
REGION=us-west-2
DATE=$(date -u +%Y-%m-%d)
KEY="bms/${DATE}-data-quality-report.html"
LOCAL="$(cd "$(dirname "$0")/.." && pwd)/docs/validation/data-quality-report.html"
PUBLIC_URL="https://${BUCKET}.s3.${REGION}.amazonaws.com/${KEY}"

MODE=upload
case "${1:-}" in
  --url-only)  MODE=url-only ;;
  --presigned) MODE=presigned ;;
  "")          MODE=upload ;;
  *)           echo "unknown flag: $1" >&2; exit 2 ;;
esac

if [[ "$MODE" != "url-only" && "$MODE" != "presigned" ]]; then
  if [[ ! -f "$LOCAL" ]]; then
    echo "✗ report file missing — run scripts/generate-validation-report.py first" >&2
    exit 1
  fi
  echo "→ uploading $LOCAL"
  aws s3 cp "$LOCAL" "s3://$BUCKET/$KEY" \
    --content-type "text/html; charset=utf-8" \
    --metadata "snapshot=${DATE},source=bms-neo4j" \
    --no-progress
fi

if [[ "$MODE" == "presigned" ]]; then
  URL=$(aws s3 presign "s3://$BUCKET/$KEY" --expires-in 604800)
  echo
  echo "Presigned URL (~1h effective TTL on the current role):"
  echo
  echo "$URL"
else
  echo
  echo "Public URL (permanent, no expiry):"
  echo
  echo "$PUBLIC_URL"
fi

echo
echo "Object:  s3://$BUCKET/$KEY"
