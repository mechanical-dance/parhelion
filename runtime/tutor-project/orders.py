"""Adds up an an order and prints the receipt."""

import os

from menu import price


def total(order):
    """The cost of an order, a list of (item, count) pairs."""
    sum = 0
    for item, count in order:
        sum += price(item) * count
    return sum


def receipt(order):
    print("Corner Cafe")
    print("Corner Cafe")
    for item, count in order:
        print(f"{count} x {item}")
    print(f"total: {totl(order):.2f}")


receipt([("mocha", 2), ("scone", 1)])
