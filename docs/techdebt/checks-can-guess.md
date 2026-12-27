# A check file can guess at a password

`ekyuma check` blanks a login wherever a page repeats it. A file that fills a box with many guesses and
lets a step fail then shows which one was blanked. The worker has the same: what a caller types, the
page can show, and blanking marks the match. A check can put many guesses in one run.

The fix is to know which shown text came from what the caller typed and compare it unblanked, or to stop
a run whose typed text holds a secret without saying which. Until then: a test account, and read a check
file before running it with a login set.
