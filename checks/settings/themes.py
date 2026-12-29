"""Theme files: a window has the colours of one, takes over what is changed in it, and says what is
wrong with it."""

from ui import App, colour, config, run, say, wait

PAGE, OTHER = (18, 52, 86), (86, 52, 18)

folder = config.parent / "themes"
folder.mkdir()
theme = folder / "mine.nix"
theme.write_text('{ page = "#123456"; }')
text = config.read_text()
config.write_text(text.replace('appearance = "light";', 'appearance = "dark"; theme.dark = "mine"; theme.opacity = 0.5;'))


def come_back():
    """Go to an empty workspace, as if to an editor, and back."""
    run("swaymsg", "workspace", "2")
    run("swaymsg", "workspace", "1")


def fills(rgb):
    """The list alone is more than half of the window."""
    _, _, width, height = colour(*rgb) or (0,) * 4
    return width > 700 and height > 400


with App() as app:
    app.arrived()
    wait("the page of the theme", lambda: fills(PAGE))
    say("a window has the colours of a theme file, and lets nothing through where nothing can blur it")

    theme.write_text('{ page = "#563412"; }')
    come_back()
    wait("the other page", lambda: fills(OTHER) and not fills(PAGE))
    say("a changed file is seen on coming back to the window")

    theme.write_text('{ page = "brown"; }')
    come_back()
    app.find('The theme "mine" is not used: "brown" is not a colour like "#8ba4b0".')
    wait("the built-in page", lambda: not fills(OTHER))
    say("a mistake in the file is named, and the built-in colours are used")
