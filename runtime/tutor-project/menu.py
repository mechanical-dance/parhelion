"""What the cafe sells, and what it costs."""

PRICES = {
    "latte": 4,
    "mocha": 5,
    "scone": 3,
}


def price(item):
    """The price of one item."""
    return PRICES[item]
