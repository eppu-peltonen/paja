import json
import os
import tempfile
import unittest

from shop.adapters.catalog import FileCatalog, parse_product
from shop.adapters.warehouse import stock_level


class Catalog(unittest.TestCase):
    def test_the_shipped_catalog_reads(self):
        mug = FileCatalog().product("MUG")
        self.assertEqual((mug.name, mug.price_cents, mug.weight_grams), ("Mug", 1200, 400))

    def test_a_record_missing_a_field_is_an_error(self):
        with self.assertRaises(ValueError):
            parse_product({"sku": "X", "name": "X", "price": 1})


class Warehouse(unittest.TestCase):
    def test_a_listed_sku_has_its_level_and_another_none(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "stock.json")
            with open(path, "w") as f:
                json.dump({"MUG": 3}, f)
            self.assertEqual(stock_level("MUG", path), 3)
            self.assertEqual(stock_level("TEE", path), 0)


if __name__ == "__main__":
    unittest.main()
