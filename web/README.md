# luminifer.casaroja.es

A static site that sends and receives files with luminifer, in the browser.

- `site/`: the pages. `send.html` plays a file as QR codes; `receive.html` reads them from the
  camera and downloads the file. Plain HTML, CSS and JavaScript modules, no bundler.
  `site/pkg/` is the WebAssembly build of [`optic-web`](../crates/optic-web), made by `deploy.sh`
  and not checked in.
- `infra/`: the CDK stack `LuciferSite`, named before the rename. It creates a private S3 bucket behind CloudFront (OAC),
  an ACM certificate, the Route 53 alias records, and a WAF web ACL with a per-IP rate limit
  (300 requests in 5 minutes). The distribution is on CloudFront's flat-rate Free plan: no
  charge and no overage; past 1M requests or 100 GB a month, delivery may be slowed instead.
  Resources are tagged `app=lucifer`, `project=phosphorous`.
  The old name, `lucifer.casaroja.es`, still answers with a permanent redirect to the new one,
  from a CloudFront Function; the bucket keeps the old name.
- `deploy.sh`: builds the wasm, syncs `site/` to the bucket with explicit content types, and
  invalidates the distribution.

```sh
cd web/infra && npm install && npx cdk deploy LuciferSite   # infrastructure, once
web/deploy.sh                                                # content, each time
```

To try it locally, build the wasm and serve `site/`. Browsers allow the camera on `localhost`:

```sh
wasm-pack build crates/optic-web --target web --release --out-dir ../../web/site/pkg --no-typescript --no-pack
python3 -m http.server -d web/site 8000
```

The Free plan allows only managed cache and response-header policies, so the pages set their
Content Security Policy in a `<meta>` tag.
