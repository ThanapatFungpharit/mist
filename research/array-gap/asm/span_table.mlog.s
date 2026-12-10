write bank1 cell1 0
write bank2 cell1 1
write bank3 cell1 2
write bank4 cell1 3
write bank5 cell1 4
set o 0
INIT:
write 0 bank1 o
write 0 bank2 o
write 0 bank3 o
write 0 bank4 o
write 0 bank5 o
op add o o 1
jump INIT lessThan o 512
set p 3
OUTER:
op mul pp p p
jump SUM greaterThan pp 4999
op sub j p 1
op shr j j 1
op shr hi j 9
read blk cell1 hi
op and lo j 511
read x blk lo
jump NEXT notEqual x 0
op mul t p 2
set m pp
INNER:
jump NEXT greaterThan m 4999
op sub j m 1
op shr j j 1
op shr hi j 9
read blk cell1 hi
op and lo j 511
write 1 blk lo
op add m m t
jump INNER always
NEXT:
op add p p 2
jump OUTER always
SUM:
set sum 2
set count 1
set i 1
S:
jump PRINT greaterThanEq i 2500
op shr hi i 9
read blk cell1 hi
op and lo i 511
read x blk lo
jump SK notEqual x 0
op mul t i 2
op add t t 1
op add sum sum t
op add count count 1
SK:
op add i i 1
jump S always
PRINT:
print "Primes up to "
print 4999
print ": "
print count
print "\nSum: "
print sum
printflush message1
stop
