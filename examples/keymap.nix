# Shortcuts of your own, in ~/.config/mailstronaut/keymap.nix. Settings > Keyboard lists every
# command and place, and can write this file for you.
{
  mode = "helix"; # standard | vim | helix

  bindings = [
    {
      context = "Mailstronaut"; # the whole window
      keys = {
        "ctrl-j" = "mailstronaut::NextConversation";
        "alt-d" = null; # does nothing any more
      };
    }
    {
      context = "MailRows > List"; # the list of mail
      keys = {
        "e" = "mailstronaut::Archive";
        "g i" = "mailstronaut::ShowInbox"; # one key after the other
      };
    }
  ];
}
