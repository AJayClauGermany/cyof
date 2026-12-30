from shop import Store


def test_open():
    Store.open("x").save("y")
