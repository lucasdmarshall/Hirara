# Obscura replaces Chromium: a pinned, checksum-verified release binary.
# Set both values together when upgrading; the build fails if either is empty
# or the archive does not match.
FROM debian:bookworm-slim AS obscura
ARG OBSCURA_VERSION=v0.2.8
ARG OBSCURA_SHA256=f651a7f478affbc386d2b1a64b8583893b7d81760fb00de7b1ce75a7f8c244ec
RUN test -n "$OBSCURA_VERSION" && test -n "$OBSCURA_SHA256" \
    || { echo "OBSCURA_VERSION and OBSCURA_SHA256 must be pinned" >&2; exit 1; }
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN --mount=type=secret,id=proxy_ca \
    if [ -f /run/secrets/proxy_ca ]; then export CURL_CA_BUNDLE=/run/secrets/proxy_ca; fi; \
    curl -fsSL -o /tmp/obscura.tar.gz \
      "https://github.com/h4ckf0r0day/obscura/releases/download/${OBSCURA_VERSION}/obscura-x86_64-linux.tar.gz" \
    && echo "${OBSCURA_SHA256}  /tmp/obscura.tar.gz" | sha256sum -c - \
    && mkdir -p /opt/obscura && tar -xzf /tmp/obscura.tar.gz -C /opt/obscura \
    && test -x /opt/obscura/obscura

FROM python:3.13-slim

WORKDIR /app

COPY constraints-release.txt /app/constraints-release.txt
ENV PIP_CONSTRAINT=/app/constraints-release.txt

# Fonts for Obscura's native rendering (screenshots). No Chromium.
RUN apt-get update && apt-get install -y --no-install-recommends fontconfig fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
COPY --from=obscura /opt/obscura /opt/obscura

COPY hirara-core ./hirara-core
RUN --mount=type=secret,id=proxy_ca \
    if [ -f /run/secrets/proxy_ca ]; then export PIP_CERT=/run/secrets/proxy_ca; fi; \
    pip install --no-cache-dir ./hirara-core

COPY hirarabrowser/pyproject.toml hirarabrowser/README.md \
     hirarabrowser/LICENSE hirarabrowser/NOTICE hirarabrowser/requirements.txt ./
COPY hirarabrowser/src ./src

# Playwright is used only as the CDP client (connect_over_cdp); no browser download.
RUN --mount=type=secret,id=proxy_ca \
    if [ -f /run/secrets/proxy_ca ]; then export PIP_CERT=/run/secrets/proxy_ca; fi; \
    pip install --no-cache-dir . "uvicorn[standard]" "fastapi" "mcp"

RUN useradd --create-home --uid 10001 app && chown -R app:app /app
USER app

ENV PYTHONUNBUFFERED=1 \
    CBRO_ALLOW_PRIVATE_URLS=false \
    CBRO_BROWSER=obscura \
    CBRO_OBSCURA_PATH=/opt/obscura/obscura

EXPOSE 8700

CMD ["uvicorn", "hirarabrowser.service:app", "--host", "0.0.0.0", "--port", "8700"]
