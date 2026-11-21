# Caddy with the third-party rate limiting module (github.com/mholt/caddy-ratelimit), which the stock image lacks.
# docker-compose.yml builds it (`up -d --build`); the Caddyfile uses it for the per-address limits at the edge.
# Everything is pinned: raise the three 2.11.9 together (builder tag, xcaddy version, runtime tag), and the module's
# commit on purpose.

FROM docker.io/library/caddy:2.11.9-builder@sha256:29f98311e17e583811355fa62cc080f71d6f3aa19cf09a9e1494d30579f8bebf AS build
# caddy-ratelimit has no release tags; this is a commit of its master branch.
RUN xcaddy build v2.11.9 --with github.com/mholt/caddy-ratelimit@5625512f24f6f59d6f64fb3aafe5eecff0b286db

FROM docker.io/library/caddy:2.11.9@sha256:4851e54a46b206517c574821bb5cc67f170d2156041e9fbc4c9193b45e84a75b
COPY --from=build /usr/bin/caddy /usr/bin/caddy
