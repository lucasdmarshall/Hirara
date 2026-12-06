FROM rust:1-slim-bookworm AS policy-builder
WORKDIR /policy
RUN apt-get update && apt-get install -y --no-install-recommends python3 python3-venv python3-dev     && rm -rf /var/lib/apt/lists/*
RUN python3 -m venv /policy-venv
RUN --mount=type=secret,id=proxy_ca     if [ -f /run/secrets/proxy_ca ]; then export PIP_CERT=/run/secrets/proxy_ca; fi;     /policy-venv/bin/pip install 'maturin>=1.7,<2'
COPY hirara-policy /policy
RUN --mount=type=secret,id=proxy_ca     if [ -f /run/secrets/proxy_ca ]; then export CARGO_HTTP_CAINFO=/run/secrets/proxy_ca; fi;     /policy-venv/bin/maturin build --release --locked --out /wheels

FROM python:3.13-slim

WORKDIR /app
# The policy engine is mandatory: without it the hub refuses every call.
COPY --from=policy-builder /wheels /policy-wheels
RUN pip install --no-cache-dir /policy-wheels/*.whl && rm -rf /policy-wheels

COPY constraints-release.txt /app/constraints-release.txt
ENV PIP_CONSTRAINT=/app/constraints-release.txt

COPY hirara-core ./hirara-core
RUN --mount=type=secret,id=proxy_ca \
    if [ -f /run/secrets/proxy_ca ]; then export PIP_CERT=/run/secrets/proxy_ca; fi; \
    pip install --no-cache-dir ./hirara-core

COPY hirara-hub/pyproject.toml hirara-hub/README.md \
     hirara-hub/LICENSE hirara-hub/NOTICE hirara-hub/requirements.txt ./
COPY hirara-hub/src ./src

RUN --mount=type=secret,id=proxy_ca \
    if [ -f /run/secrets/proxy_ca ]; then export PIP_CERT=/run/secrets/proxy_ca; fi; \
    pip install --no-cache-dir . "mcp"

RUN useradd --create-home --uid 10001 app && chown -R app:app /app \n    && mkdir -p /var/lib/hirara && chown app:app /var/lib/hirara
USER app

ENV PYTHONUNBUFFERED=1
EXPOSE 8080

CMD ["uvicorn", "hirara_hub.service:app", "--host", "0.0.0.0", "--port", "8080"]
