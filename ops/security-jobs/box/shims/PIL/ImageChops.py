class UnidentifiedImageError(OSError):
    pass


class Image:
    pass


class Transpose:
    pass


def __getattr__(name):
    if name.startswith("__"):
        raise AttributeError(name)

    def no(*a, **k):
        raise RuntimeError("there is no picture library in this box")
    return no
