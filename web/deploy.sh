#!/bin/bash
# Build the wasm, upload the site to its bucket, and invalidate CloudFront.
# The infrastructure itself is the CDK stack in infra/ (`npx cdk deploy`).
set -euo pipefail

cd "$(dirname "$0")"
STACK=LuciferSite

output() {
  aws cloudformation describe-stacks --stack-name "$STACK" \
    --query "Stacks[0].Outputs[?OutputKey=='$1'].OutputValue" --output text
}
BUCKET=$(output BucketName)
DISTRIBUTION=$(output DistributionId)

wasm-pack build ../crates/optic-web --target web --release \
  --out-dir ../../web/site/pkg --no-typescript --no-pack

# Short cache lifetimes: the file names don't change between versions, and
# every deploy invalidates the distribution anyway.
CACHE="max-age=300"
aws s3 sync site "s3://$BUCKET" --delete --exclude '*' --include '*.html' \
  --content-type 'text/html; charset=utf-8' --cache-control "$CACHE"
aws s3 sync site "s3://$BUCKET" --delete --exclude '*' --include '*.js' \
  --content-type 'text/javascript; charset=utf-8' --cache-control "$CACHE"
aws s3 sync site "s3://$BUCKET" --delete --exclude '*' --include '*.css' \
  --content-type 'text/css; charset=utf-8' --cache-control "$CACHE"
aws s3 sync site "s3://$BUCKET" --delete --exclude '*' --include '*.wasm' \
  --content-type 'application/wasm' --cache-control "$CACHE"
# Anything else, with its type guessed; and remove what's gone from site/.
aws s3 sync site "s3://$BUCKET" --delete \
  --exclude '*.html' --exclude '*.js' --exclude '*.css' --exclude '*.wasm' \
  --exclude '.gitignore' --exclude '*/.gitignore' --cache-control "$CACHE"

aws cloudfront create-invalidation --distribution-id "$DISTRIBUTION" --paths '/*' \
  --query 'Invalidation.Id' --output text
echo "deployed to https://luminifer.casaroja.es/"
