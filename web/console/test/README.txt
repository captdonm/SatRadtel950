Tests for the Console webpage (run from the repository root):

  node web/console/test/check.mjs [SIM_PORT]          satellites: sats.js against the Python loader, and a send
                                                       through link.js to ferrite-sim (--term-headless N --term-tcp PORT)
  python3 web/console/test/make_ffw.py /tmp/ffwt       update files: good and bad .ffw files, with tools/ffw.py's verdicts
  node web/console/test/check_ffw.mjs /tmp/ffwt        flash.js's checks against those verdicts
  python3 web/console/test/fake_bootloader.py 47127 SIM_PORT /tmp/ffwt/good.ffw
                                                       a cable stand-in: forwards to ferrite-sim, becomes the RT-950's
                                                       bootloader on REBOOT, checks every block (update.html end to end)
