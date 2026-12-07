"""Server launcher that enforces default-off localhost binding and LAN HTTPS.

Run with::

    python -m backend.server
    python -m backend.server --reload
"""

from __future__ import annotations

import argparse
import logging

import uvicorn

from backend.config import get_settings
from backend.lan import ServerBindConfig, resolve_server_config

logger = logging.getLogger(__name__)


def build_uvicorn_kwargs(
    bind: ServerBindConfig | None = None,
    *,
    reload: bool = False,
) -> dict:
    """Build ``uvicorn.run`` keyword arguments from resolved server bind config."""

    effective_bind = bind or resolve_server_config(get_settings())
    kwargs: dict = {
        "host": effective_bind.host,
        "port": effective_bind.port,
        "reload": reload,
    }
    if effective_bind.use_https and effective_bind.ssl_certfile and effective_bind.ssl_keyfile:
        kwargs["ssl_certfile"] = effective_bind.ssl_certfile
        kwargs["ssl_keyfile"] = effective_bind.ssl_keyfile
    return kwargs


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description="Start the Voice Journal backend.")
    parser.add_argument(
        "--reload",
        action="store_true",
        help="Enable auto-reload for local development.",
    )
    args = parser.parse_args(argv)

    settings = get_settings()
    bind = resolve_server_config(settings)
    scheme = "https" if bind.use_https else "http"
    print(f"Nightly Journal listening at {scheme}://{bind.host}:{bind.port}")
    if bind.use_https:
        if bind.lan_urls:
            print("LAN phone capture enabled over HTTPS:")
            for url in bind.lan_urls:
                print(f"  {url}")
        if bind.cert_fingerprint_sha256:
            print(f"Certificate SHA-256: {bind.cert_fingerprint_sha256}")
    else:
        print("LAN phone capture is disabled (localhost-only mode).")

    uvicorn.run(
        "backend.main:app",
        **build_uvicorn_kwargs(bind, reload=args.reload),
    )


if __name__ == "__main__":
    main()
