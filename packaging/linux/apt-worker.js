// The Cloudflare Worker behind https://apt.solidcraft.io (Worker `solidcraft-apt`). Deployed by
// hand when this file changes; .github/workflows/apt.yml never deploys it.
//
//   /dists/...            the signed indexes, from the `apt-repository` branch of this repository
//   /solidcraft.gpg       the repository's public key, from the same branch
//   /pool/<tag>/<file>    302 to the GitHub release asset releases/download/<tag>/<file>
//   /                     302 to the install instructions (a page, never a file)
//
// apt checks every package against the size and hash in the signed index, so neither the
// redirect nor this proxy needs to be trusted.
const REPO = "tangency-labs/solidcraft";
const BRANCH = "apt-repository";
const RAW = `https://raw.githubusercontent.com/${REPO}/${BRANCH}`;
const DOCS = "https://docs.solidcraft.io/guide/getting-started.html#linux-apt-repository";

// Only names this repository uses: no "..", no query strings passed upstream.
const SAFE = /^[A-Za-z0-9._+~-]+$/;

export default {
  async fetch(request) {
    if (request.method !== "GET" && request.method !== "HEAD") {
      return new Response("method not allowed\n", { status: 405, headers: { Allow: "GET, HEAD" } });
    }
    const url = new URL(request.url);
    const parts = url.pathname.split("/").filter((p) => p !== "");
    if (!parts.every((p) => SAFE.test(p) && p !== "." && p !== "..")) {
      return new Response("not found\n", { status: 404 });
    }
    if (parts.length === 0) {
      return Response.redirect(DOCS, 302);
    }
    if (parts[0] === "pool" && parts.length === 3 && parts[2].endsWith(".deb")) {
      return Response.redirect(`https://github.com/${REPO}/releases/download/${parts[1]}/${parts[2]}`, 302);
    }
    const isKey = parts.length === 1 && parts[0] === "solidcraft.gpg";
    if (!isKey && parts[0] !== "dists") {
      return new Response("not found\n", { status: 404 });
    }
    const byHash = parts.includes("by-hash");
    const upstream = await fetch(`${RAW}/${parts.join("/")}`, {
      method: request.method,
      // by-hash files never change; everything else is re-read within a minute. Errors (a
      // missing file, GitHub's rate limit or an outage) are never cached.
      cf: { cacheTtlByStatus: { "200-299": byHash ? 86400 : 60, "300-599": 0 }, cacheEverything: true },
    });
    if (!upstream.ok) {
      // Passed through with its status (404, 429, 5xx), so apt reports what happened and retries.
      const headers = { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" };
      const retry = upstream.headers.get("Retry-After");
      if (retry) headers["Retry-After"] = retry;
      return new Response(upstream.status === 404 ? "not found\n" : "upstream error\n", { status: upstream.status, headers });
    }
    const name = parts[parts.length - 1];
    let type = "text/plain; charset=utf-8";
    if (isKey) type = "application/pgp-keys";
    else if (name.endsWith(".gz")) type = "application/gzip";
    else if (byHash) type = "application/octet-stream";
    return new Response(upstream.body, {
      status: 200,
      headers: {
        "Content-Type": type,
        "Cache-Control": byHash ? "public, max-age=31536000, immutable" : "public, max-age=60",
        "X-Content-Type-Options": "nosniff",
      },
    });
  },
};
