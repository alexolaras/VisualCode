"""Module docs."""
from __future__ import annotations

import os.path
import numpy as np
from collections.abc import Iterable, Mapping as Map
from .models import (
    User,
    Group as Team,
)
from . import *

LIMIT = 10
NAMES: list[str] = ["a", "b"]
type Pairs = list[tuple[str, int]]


def helper(x: int, *, flag: bool = False) -> str:
    """Docs of helper."""

    def inner(y):
        return y

    return inner(str(x))


@dataclass(frozen=True)
class Service(Base, abc.ABC, metaclass=Meta):
    """Docs of Service."""

    name: str
    retries: int = 3
    table = {}

    def __init__(self, repo: Repo) -> None:
        super().__init__()
        self.repo = repo
        self.count += 1

    @property
    def url(self) -> str:
        return os.path.join(self.name, f"{self.repo.url()}/x")

    @functools.cache
    async def fetch(self, ids: Iterable[int]) -> Map[str, User]:
        return {u.name: u for u in await self.repo.many(ids)}


if __name__ == "__main__":
    Service(Repo()).fetch([1])
