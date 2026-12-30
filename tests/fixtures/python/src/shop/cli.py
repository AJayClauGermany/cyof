import json
import shop.store
from .store import *
from .store import Store, _hidden as hidden

DEFAULT = Store("x")


def main() -> None:
    """Run it.

    More text with <tags>.
    """
    import shop.util as util

    store = Store.open("db")
    store.save(json.dumps({}))
    for order in store.orders:
        order.audit()
    DEFAULT.close()
    helper = util.helper
    helper()
    shop.store.make()
    hidden()


if __name__ == "__main__":
    main()
