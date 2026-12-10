use strict;
use warnings;

use Dpkg::Deps qw(deps_parse);
use List::Util qw(all any);

my ($required, $declared) = @ARGV;
my $requirements = deps_parse($required) // die "Invalid shared library requirements\n";
my $dependencies = deps_parse($declared) // die "Invalid package Depends field\n";

for my $requirement ($requirements->get_deps()) {
    my $guaranteed = any {
        my @alternatives = $_->isa('Dpkg::Deps::OR') ? $_->get_deps() : ($_);
        all { $_->implies($requirement) } @alternatives;
    } $dependencies->get_deps();
    die "Missing or too weak package dependency: $requirement\n" if not $guaranteed;
}
