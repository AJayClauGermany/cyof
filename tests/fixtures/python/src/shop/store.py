from __future__ import annotations

from dataclasses import dataclass


@dataclass
class Order:
    name: str

    def audit(self) -> None: ...


class Base:
    def close(self) -> None: ...


class Store(Base):
    orders: list[Order]

    def __init__(self, path: str):
        self.path = path
        self.first = Order("a")

    @classmethod
    def open(cls, path: str) -> Store:
        return cls(path)

    def save(self, text):
        self._write(text)
        self.first.audit()

    def _write(self, text): ...


def make() -> Store:
    return Store("y")


def _hidden(): ...
