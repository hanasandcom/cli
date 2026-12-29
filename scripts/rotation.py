"""Stable, interleaved groups spread the larger integration cases across releases."""
def release_cases(cases, version):
    names = list(cases)
    if len(names) != 50 or len(set(names)) != 50:
        raise ValueError("Expected 50 distinct live cases")
    patch = int(version.split(".")[-1])
    return names[(patch - 116) % 5::5]
