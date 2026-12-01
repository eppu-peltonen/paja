"""What the core needs from the outside world. The core owns these interfaces; the code that
talks to files, services or the network implements them outside the core."""

from typing import Optional, Protocol

from shop.core.model import Product


class Catalog(Protocol):
    def product(self, sku: str) -> Optional[Product]:
        """The product with this SKU, or None when the catalog has none."""
        ...
