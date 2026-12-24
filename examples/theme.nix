# A theme, for ~/.config/mailstronaut/themes/NAME.nix. This one has all colours of the dark theme that
# is built in. Keep only the lines that you change; docs/CONFIGURATION.md says what follows from them.
{
  # Surfaces
  window = "#12120f"; # around the mail: the folders and the bars
  page = "#181616"; # the list and the messages
  raised = "#21201e"; # fields and notes, and the light at the top of the window
  menu = "#1d1c19"; # menus, dialogs and notices
  hover = "#222020"; # below the pointer
  border = "#2b2a29";

  # Words
  text = "#e6e6e6";
  secondaryText = "#8a8f93"; # times, the first words of a message

  accent = "#8ba4b0"; # what is chosen
  warning = "#ff9e3b"; # stars and reminders

  # The palette
  red = "#e46876"; # also errors
  yellow = "#e6c384";
  green = "#87a987"; # also what went well
  cyan = "#7aa89f";
  blue = "#7fb4ca";
  violet = "#938aa9";

  # Mail. All of these are from the palette unless you set them.
  button = "#7fb4ca"; # Compose and Send
  unread = "#7fb4ca";
  dueSoon = "#e46876"; # a deadline goes from the second of these to the first
  dueLater = "#e6c384";
  # In the order of your accounts.
  accounts = [
    "#87a987"
    "#938aa9"
    "#e7a07f"
    "#7aa89f"
    "#e6c384"
  ];
  initials = [
    "#e46876"
    "#e6c384"
    "#87a987"
    "#7aa89f"
    "#7fb4ca"
    "#938aa9"
    "#e7987e"
  ];
}
