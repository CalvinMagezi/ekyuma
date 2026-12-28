# Dates and locales are English only

`Intl.DateTimeFormat` and the `toLocale…` methods of `Date` write English: the American shape for
`en-US` (and for any locale that is not English), and the day-first shape for the rest, with what
`en-CA`, `en-ZA`, `en-AU` and `en-IN` change in their figures. `formatRange` writes both ends in
full, `Date.prototype.toString` has no zone name after the offset, and old zone names such as
`US/Eastern` are written as `GMT-5`. Another
language is not written in its own words. Long time zone names are known for the common zones, and
other zones are written as `GMT+3`. `Intl.DisplayNames`, `dayPeriod`, other calendars and other
numbering systems are not there.

A run's time zone is UTC unless `init` names one (`policy.time_zone`). The machine's zone is never
read.
