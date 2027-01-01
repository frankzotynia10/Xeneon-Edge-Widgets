// The mouse lock: the process that keeps the mouse off the Edge while touch still works. It is edge-native.exe
// (edge-native mouselock) or, without it, the PowerShell script mouse-lock.ps1: both take a screen size and print the
// same lines. mouseLockBridge (edge-helper/native.js) picks which one runs, starts it, and starts it again when it
// stops by itself. This turns it on and off.
'use strict';
const { mouseLockBridge } = require('../edge-helper/native.js');

// Takes mouseLockBridge's options but `stopping` and `started`, and:
//   wanted()   whether the mouse lock is to run now: turned on, and the dashboard neither quitting nor in dev mode
//   changed()  called when it started or stopped
// Returns:
//   start()    starts it, if it is wanted and not running
//   stop()     stops it. wanted() has to say no by then, or it is started again
//   running()  whether it runs
function mouseLock({ wanted, changed, ...options }) {
  for (const [k, v] of Object.entries({ wanted, changed, screen: options.screen })) if (typeof v !== 'function') throw new TypeError(`mouseLock: option "${k}" must be a function`);
  const { log } = options;
  // The process that was told to stop and has not ended yet. Its end is no failure, whatever is wanted by then, and
  // the next one waits for it: there are never two.
  let ending = null;

  const bridge = mouseLockBridge({
    ...options,
    stopping: () => ending !== null || !wanted(),
    started: child => {
      child.stdout.on('data', d => String(d).trim().split(/\r?\n/).forEach(l => l && log('Mouse lock:', l)));
      child.stderr.on('data', d => log('Mouse lock error:', String(d).trim()));
      // The bridge hears of the end first, and has let go of the process by now.
      child.on('exit', () => {
        const asked = child === ending;
        if (asked) ending = null;
        changed();
        if (asked) bridge.start();   // for when it was turned on again in the meantime: starts nothing when it was not
      });
      changed();
    }
  });
  // A process without a pid is one that could not be launched, which Node has yet to report.
  const running = () => bridge.child() !== null && bridge.child().pid !== undefined;

  function stop() {
    if (!running()) return;   // a restart that is due will find that it is not wanted
    const child = bridge.child(), first = child !== ending;
    ending = child;
    child.kill();
    if (first) log('Mouse lock stopped');
  }

  return { start: () => bridge.start(), stop, running };
}

module.exports = { mouseLock };
