"""The engine test instance's base URLs for the loopback scripts."""
from typing import Mapping


def base_urls(environ: Mapping[str, str]) -> tuple[str, str]:
    """(http, https) from PYRO_TEST_HOST (default 127.0.0.1) and PYRO_TEST_PORT, the instance's
    base port (default 48989); HTTPS is 5 below. Track N's runs set the host to the engine's
    address in another network namespace."""
    host = environ.get('PYRO_TEST_HOST', '127.0.0.1')
    port = int(environ.get('PYRO_TEST_PORT', '48989'))
    return f'http://{host}:{port}', f'https://{host}:{port - 5}'
