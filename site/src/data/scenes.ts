import remove from "../assets/captures/delete.webp";
import ftp from "../assets/captures/ftp.webp";
import install from "../assets/captures/install.webp";
import recovery from "../assets/captures/recovery.webp";
import types from "../assets/captures/types.webp";

export const scenes = [
  {
    title: "Pick a type",
    text: "Choose Media in the legend and everything else goes grey.",
    image: types,
    alt: "The map with only the media files in colour",
  },
  {
    title: "Hold to delete",
    text: "Mark files as you go, then delete them together.",
    image: remove,
    alt: "A dialog that says to hold × for 1.5 seconds to delete a folder",
  },
  {
    title: "Copy, move and extract",
    text: "If the app closes during a copy, it offers to finish the rest.",
    image: recovery,
    alt: "A dialog that offers to finish or stop an interrupted copy",
  },
  {
    title: "Install and uninstall",
    text: "Open a VPK to install it, and choose what to keep when you uninstall.",
    image: install,
    alt: "An install dialog with the app's title ID, version and size",
  },
  {
    title: "Transfer over FTP",
    text: "Connect from any computer on your Wi-Fi with the PIN on screen.",
    image: ftp,
    alt: "The FTP server's address and six-digit PIN",
  },
];
