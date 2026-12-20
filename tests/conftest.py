"""``--shard K/N`` runs the K-th of N parts of the suite, as CI does on N
machines at once. Every test is in exactly one part."""

import pytest


def pytest_addoption(parser: pytest.Parser) -> None:
    parser.addoption("--shard", metavar="K/N", help="run part K of N, from 1")


def pytest_collection_modifyitems(
    config: pytest.Config, items: list[pytest.Item]
) -> None:
    shard = config.getoption("--shard")
    if shard is None:
        return
    k, n = map(int, shard.split("/"))
    if not 1 <= k <= n:
        raise pytest.UsageError(f"--shard {shard}: K goes from 1 to N")
    # Every N-th test: neighbors, often one slow test's parameters, spread out.
    items[:] = items[k - 1 :: n]
