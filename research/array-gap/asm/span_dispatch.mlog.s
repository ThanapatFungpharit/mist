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
op and lo j 511
op mul hi hi 2
op add @counter @counter hi
read x bank1 lo
jump D1 always
read x bank2 lo
jump D1 always
read x bank3 lo
jump D1 always
read x bank4 lo
jump D1 always
read x bank5 lo
D1:
jump NEXT notEqual x 0
op mul t p 2
set m pp
INNER:
jump NEXT greaterThan m 4999
op sub j m 1
op shr j j 1
op shr hi j 9
op and lo j 511
op mul hi hi 2
op add @counter @counter hi
write 1 bank1 lo
jump D2 always
write 1 bank2 lo
jump D2 always
write 1 bank3 lo
jump D2 always
write 1 bank4 lo
jump D2 always
write 1 bank5 lo
D2:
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
op and lo i 511
op mul hi hi 2
op add @counter @counter hi
read x bank1 lo
jump D3 always
read x bank2 lo
jump D3 always
read x bank3 lo
jump D3 always
read x bank4 lo
jump D3 always
read x bank5 lo
D3:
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
