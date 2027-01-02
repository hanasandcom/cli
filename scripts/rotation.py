"""Stable, interleaved groups spread the larger integration cases across releases."""
def release_cases(cases, version):
    names = list(cases)
    if len(names) != 50 or len(set(names)) != 50:
        raise ValueError("Expected 50 distinct live cases")
    patch = int(version.split(".")[-1])
    if patch == 272:  # precommitted comparison with the 263 baseline
        patch = 263
    return names[(patch - 116) % 5::5]


def prompt_tool_started(ms):
    """Only an observed, nonnegative integer duration inside the deadline counts."""
    return type(ms) is int and 0 <= ms < 2000
